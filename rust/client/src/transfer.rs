use crate::{Client, Command, store};
use base64::{Engine, engine::general_purpose::STANDARD};
use md5::Md5;
use reqwest::{Client as Http, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
};

const MAX_SIZE: u64 = 4 * 1024 * 1024 * 1024;
const PART_SIZE: u64 = 16 * 1024 * 1024;
/// 与服务端签发的分片地址同时到期。16 MiB 的分片需要约 150 kbit/s 的上行速度。
const PART_TIMEOUT: Duration = Duration::from_secs(900);
const UNREADABLE: &str = "文件不存在、不是普通文件或无法读取";
const STOPPED: &str = "传输中断，请重试";
type Result<T> = std::result::Result<T, String>;

pub struct Transfer {
    commands: mpsc::WeakSender<Command>,
    http: Http,
    uploads: Http,
    directory: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Upload {
    pub id: i64,
    pub conversation: i64,
    pub filename: String,
    pub size: u64,
    pub confirmed: u64,
    pub reply_to: i64,
    /// 加入发送列表的时间，毫秒。
    #[serde(default)]
    pub created: i64,
    pub caption: Option<String>,
    path: PathBuf,
    modified: std::time::SystemTime,
    checksum: String,
    voice: Option<Value>,
    #[serde(default)]
    pub(crate) temporary: bool,
}

impl Upload {
    pub(crate) fn matches_receipt(&self, receipt: &Value) -> bool {
        receipt["id"].as_i64().is_some_and(|id| id > 0)
            && receipt["client_id"] == self.id
            && receipt["conversation"] == self.conversation
            && (receipt["attachment"]["size"] == self.size
                || receipt["hidden"] == true
                || receipt["deleted"] == true)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 语音的时长（毫秒）和波形。
    pub fn voice(&self) -> Option<(i64, Vec<u8>)> {
        let voice = self.voice.as_ref()?;
        let wave = voice["waveform"].as_str().unwrap_or_default();
        let peaks = (0..wave.len() / 2)
            .filter_map(|i| u8::from_str_radix(wave.get(2 * i..2 * i + 2)?, 16).ok())
            .collect();
        Some((voice["duration_ms"].as_i64().unwrap_or(0), peaks))
    }

    /// 录音没有原文件，应用数据目录中的唯一副本随任务一起删除。
    pub fn recording(&self) -> Option<&Path> {
        self.voice.as_ref().map(|_| self.path.as_path())
    }

    pub fn set_temporary(&mut self) {
        self.temporary = true;
    }
    pub async fn prepare(
        conversation: i64,
        reply_to: i64,
        path: &Path,
        caption: Option<String>,
    ) -> Result<Self> {
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("文件名不可用")?
            .to_string();
        let path = tokio::fs::canonicalize(path)
            .await
            .map_err(|_| UNREADABLE)?;
        if path.to_str().is_none() {
            return Err("文件路径不可用".into());
        }
        let meta = tokio::fs::metadata(&path).await.map_err(|_| UNREADABLE)?;
        // 命名管道在打开时会一直等待，先排除非普通文件。
        if !meta.is_file() || File::open(&path).await.is_err() {
            return Err(UNREADABLE.into());
        }
        let size = meta.len();
        if size > MAX_SIZE {
            return Err("文件不能超过 4 GiB".into());
        }
        let modified = meta.modified().map_err(|_| "无法获取文件修改时间")?;
        let created = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |time| time.as_millis() as i64);

        Ok(Self {
            id: crate::new_client_id(),
            conversation,
            reply_to,
            path,
            filename,
            size,
            confirmed: 0,
            created,
            modified,
            checksum: String::new(),
            caption,
            voice: None,
            temporary: false,
        })
    }
}

#[derive(Deserialize)]
struct Part {
    upload: i64,
    number: u64,
    size: u64,
    offset: u64,
    length: u64,
    url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadSource {
    pub conversation: i64,
    pub message: i64,
    pub item: Option<i64>,
}

#[derive(Deserialize)]
struct Download {
    url: String,
    checksum: String,
    size: u64,
}

impl Client {
    pub fn transfer(&self) -> Result<Transfer> {
        Transfer::new(self.commands.downgrade(), self.directory.clone())
    }
}

async fn digest(file: &mut File, size: u64) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut left = size;
    let mut buffer = vec![0; 256 * 1024];
    while left > 0 {
        let n = left.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..n])
            .await
            .map_err(|_| "无法读取文件")?;
        hasher.update(&buffer[..n]);
        left -= n as u64;
    }
    file.rewind().await.map_err(|_| "无法再次读取文件")?;
    Ok(format!("{:x}", hasher.finalize()))
}

impl Transfer {
    pub(crate) fn new(commands: mpsc::WeakSender<Command>, directory: PathBuf) -> Result<Self> {
        let builder = || {
            Http::builder()
                .no_proxy()
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(10))
        };
        // reqwest 从发出请求起计算读取超时，上传请求体期间不会重置，因此上传不能设置它。
        // 上传途中断网由 reqwest 默认的 TCP_USER_TIMEOUT（Linux，30 秒）发现。
        let http = builder().read_timeout(Duration::from_secs(45)).build();
        let uploads = builder().build();
        Ok(Self {
            commands,
            http: http.map_err(|_| "无法创建附件客户端")?,
            uploads: uploads.map_err(|_| "无法创建附件客户端")?,
            directory,
        })
    }

    pub(crate) async fn rpc(&self, method: &'static str, p: Value) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .upgrade()
            .ok_or(STOPPED)?
            .send(Command::Request(method, p, tx))
            .await
            .map_err(|_| STOPPED)?;
        rx.await
            .map_err(|_| STOPPED)?
            .map_err(|refusal| refusal.reason)
    }

    pub async fn upload(&self, conversation: i64, reply_to: i64, path: &Path) -> Result<Value> {
        self.resume(
            Upload::prepare(conversation, reply_to, path, None).await?,
            |_| {},
            std::future::ready(()),
        )
        .await
    }

    /// 登记录音并复制到应用数据目录，返回可交给 `resume` 的任务。
    pub async fn stage_voice(
        &self,
        conversation: i64,
        reply_to: i64,
        path: &Path,
        duration_ms: i64,
        waveform: String,
    ) -> Result<Upload> {
        let mut job = Upload::prepare(conversation, reply_to, path, None).await?;
        job.voice = Some(json!({"duration_ms":duration_ms,"waveform":waveform}));
        if let Err(e) = self.keep_recording(&mut job).await {
            self.forget(job.id).await;
            return Err(e);
        }
        Ok(job)
    }

    async fn keep_recording(&self, job: &mut Upload) -> Result<()> {
        let recordings = self.directory.join("recordings");
        let target = recordings.join(format!("{}.m4a", job.id));
        let source = std::mem::replace(&mut job.path, target);
        // 先登记任务再写入文件，中途退出也不会留下无人清理的录音。
        self.track(job).await?;
        store::private_directory(&recordings).map_err(|_| "无法创建录音目录")?;
        tokio::fs::copy(source, &job.path)
            .await
            .map_err(|_| "无法保存录音")?;
        job.modified = tokio::fs::metadata(&job.path)
            .await
            .and_then(|meta| meta.modified())
            .map_err(|_| "无法获取文件修改时间")?;
        self.track(job).await
    }

    async fn forget(&self, upload: i64) {
        if let Some(tx) = self.commands.upgrade() {
            let _ = tx.send(Command::ForgetUpload(upload)).await;
        }
    }

    async fn track(&self, job: &Upload) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .upgrade()
            .ok_or(STOPPED)?
            .send(Command::Upload(job.clone(), tx))
            .await
            .map_err(|_| STOPPED)?;
        rx.await.map_err(|_| STOPPED)?
    }

    /// `progress` 在服务器接受任务和确认每个分片后收到已确认的字节数。
    /// 全部分片确认后等 `turn` 完成再发出消息，让同一会话的附件按加入顺序到达。
    pub async fn resume(
        &self,
        mut job: Upload,
        progress: impl FnMut(u64),
        turn: impl Future<Output = ()>,
    ) -> Result<Value> {
        let mut file = File::open(&job.path).await.map_err(|_| "无法打开原文件")?;
        let meta = file.metadata().await.map_err(|_| "无法读取原文件")?;
        if meta.len() != job.size || meta.modified().ok() != Some(job.modified) {
            return Err("原文件已更改，无法继续上传".into());
        }
        let digest = digest(&mut file, job.size).await?;
        if !job.checksum.is_empty() && job.checksum != digest {
            return Err("原文件内容已更改，无法继续上传".into());
        }
        job.checksum = digest;
        let upload = job.id;
        let media_type = match job.filename.to_lowercase().rsplit('.').next() {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            _ => "application/octet-stream",
        };
        let mut start = json!({
            "conversation":job.conversation,"filename":job.filename,
            "size":job.size,"checksum":job.checksum,"media_type":media_type,"client_id":upload,
        });
        if let Some(voice) = &job.voice {
            start["voice"] = voice.clone();
            start["media_type"] = "audio/mp4".into();
        }
        self.track(&job).await?;
        // 两种服务端按 client_id 幂等恢复首个未确认分片，同时核对文件元数据。
        // 如果服务端已回收过期任务，同一请求可从头开始，无需更换发送编号。
        let first = self.rpc("begin_attachment", start).await?;
        let receipt = if first["message"].is_object() {
            first["message"].clone()
        } else {
            if let Err(e) = self.put_parts(&mut file, first, &mut job, progress).await {
                let _ = self.rpc("pause_attachment", json!({"upload":upload})).await;
                return Err(e);
            }
            turn.await;
            let mut params = json!({"upload":upload});
            if job.reply_to > 0 {
                params["reply_to"] = job.reply_to.into()
            }
            if let Some(caption) = &job.caption {
                params["caption"] = caption.as_str().into()
            }
            self.rpc("finish_attachment", params).await?
        };
        if !job.matches_receipt(&receipt) {
            return Err("附件回执与原任务不匹配".into());
        }
        self.forget(upload).await;
        Ok(receipt)
    }

    async fn put_parts(
        &self,
        file: &mut File,
        mut grant: Value,
        job: &mut Upload,
        mut progress: impl FnMut(u64),
    ) -> Result<()> {
        let upload = job.id;
        let size = job.size;
        let mut offset = grant["offset"]
            .as_u64()
            .filter(|&n| n <= size)
            .ok_or("无效的分片偏移")?;
        let mut number = offset / PART_SIZE + 1;
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|_| "无法定位分片")?;
        loop {
            let part: Part = serde_json::from_value(grant).map_err(|_| "无效的分片授权")?;
            if part.upload != upload || part.size != size || part.offset != offset {
                return Err("附件分片位置无效".into());
            }
            if job.confirmed != offset {
                job.confirmed = offset;
                self.track(job).await?;
            }
            progress(offset);
            if part.number == 0 {
                break;
            }
            if part.number != number
                || number > 256
                || !offset.is_multiple_of(PART_SIZE)
                || part.length != (size - offset).min(PART_SIZE)
            {
                return Err("附件分片长度无效".into());
            }
            let mut bytes = vec![0; part.length as usize];
            file.read_exact(&mut bytes)
                .await
                .map_err(|_| "读取分片失败")?;
            let md5 = STANDARD.encode(Md5::digest(&bytes));
            let response = self
                .uploads
                .put(part.url)
                .header("Content-MD5", md5)
                .body(bytes)
                .timeout(PART_TIMEOUT)
                .send()
                .await
                .map_err(|_| STOPPED)?;
            if !response.status().is_success() {
                return Err("分片上传失败".into());
            }
            let etag = response
                .headers()
                .get("ETag")
                .and_then(|v| v.to_str().ok())
                .ok_or("分片缺少 ETag")?
                .trim_matches('"');
            grant = self
                .rpc(
                    "confirm_attachment",
                    json!({"upload":upload,"number":number,"etag":etag}),
                )
                .await?;
            offset += part.length;
            number += 1;
        }
        let meta = file.metadata().await.map_err(|_| "无法读取原文件")?;
        if offset != size || meta.len() != size || meta.modified().ok() != Some(job.modified) {
            return Err("文件已更改，请重新选择".into());
        }
        Ok(())
    }

    async fn grant(&self, conversation: i64, message: i64, item: Option<i64>) -> Result<Download> {
        let mut params = json!({"conversation":conversation,"message":message});
        if let Some(position) = item {
            params["item"] = position.into();
        }
        let data = self.rpc("get_attachment", params).await?;
        let grant: Download = serde_json::from_value(data).map_err(|_| "下载授权无效")?;

        Ok(grant)
    }

    async fn read_range(&self, grant: &Download, start: u64, end: u64) -> Result<Vec<u8>> {
        let mut request = self.http.get(&grant.url);
        let partial = start > 0 || end < grant.size;
        if partial {
            request = request.header(reqwest::header::RANGE, format!("bytes={start}-{}", end - 1));
        }
        let mut response = request.send().await.map_err(|_| STOPPED)?;
        if !response.status().is_success() {
            return Err("下载失败，授权或已失效".into());
        }
        if partial {
            let range = format!("bytes {start}-{}/{}", end - 1, grant.size);
            if response.status() != reqwest::StatusCode::PARTIAL_CONTENT
                || response
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    != Some(&range)
            {
                return Err("下载分段不匹配".into());
            }
        }
        let expected = (end - start) as usize;
        let mut data = Vec::with_capacity(expected);
        while let Some(block) = response.chunk().await.map_err(|_| STOPPED)? {
            if block.len() > expected - data.len() {
                return Err("附件长度异常".into());
            }
            data.extend_from_slice(&block);
        }
        if data.len() != expected {
            return Err("附件长度不符".into());
        }
        Ok(data)
    }

    pub async fn download(&self, conversation: i64, message: i64, path: &Path) -> Result<()> {
        self.download_item(conversation, message, None, path, MAX_SIZE)
            .await
    }

    pub async fn download_voice(&self, conversation: i64, message: i64, path: &Path) -> Result<()> {
        self.download_item(conversation, message, None, path, 8 * 1024 * 1024)
            .await
    }

    pub async fn download_item(
        &self,
        conversation: i64,
        message: i64,
        item: Option<i64>,
        path: &Path,
        limit: u64,
    ) -> Result<()> {
        let source = DownloadSource {
            conversation,
            message,
            item,
        };
        self.stage_download(source, path, limit, |_, _| {})
            .await?
            .persist(path)
            .map_err(|_| "无法保存到所选位置".to_owned())
    }

    /// 校验通过后交还同目录临时文件，调用方可在提交前处理取消和覆盖确认。
    pub async fn stage_download(
        &self,
        source: DownloadSource,
        path: &Path,
        limit: u64,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<tempfile::TempPath> {
        let DownloadSource {
            conversation,
            message,
            item,
        } = source;
        let mut grant = self.grant(conversation, message, item).await?;
        if grant.size > limit.min(MAX_SIZE) {
            return Err("文件超过下载限制".into());
        }
        progress(0, grant.size);
        let mut issued = std::time::Instant::now();
        let temp = tempfile::NamedTempFile::new_in(path.parent().ok_or("无法定位下载目录")?)
            .map_err(|_| "无法写入下载目录")?;
        let (handle, tmp) = temp.into_parts();
        let mut file = File::from_std(handle);
        let mut hash = Sha256::new();
        let mut start = 0;
        const BLOCK: u64 = 4 * 1024 * 1024;
        loop {
            if issued.elapsed() > Duration::from_secs(90) {
                let new = self.grant(conversation, message, item).await?;
                if new.size != grant.size || new.checksum != grant.checksum {
                    return Err("附件已更改".into());
                }
                grant = new;
                issued = std::time::Instant::now();
            }
            let end = (start + BLOCK).min(grant.size);
            let bytes = self.read_range(&grant, start, end).await?;
            hash.update(&bytes);
            file.write_all(&bytes)
                .await
                .map_err(|_| "写入下载文件失败")?;
            progress(end, grant.size);
            if end == grant.size {
                break;
            }
            start = end;
        }
        if format!("{:x}", hash.finalize()) != grant.checksum {
            return Err("下载文件校验失败".into());
        }
        file.sync_all().await.map_err(|_| "保存文件失败")?;
        drop(file);
        Ok(tmp)
    }
}

#[cfg(test)]
pub(crate) mod tests;
