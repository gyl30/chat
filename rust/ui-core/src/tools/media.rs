use super::*;
use chat_client::{Draft, Transfer, Upload, media::Avatar};
use chat_ui_media::{avatar, voice};
use tokio::sync::watch;

use base64::{Engine, engine::general_purpose::STANDARD};
use image::ImageFormat;
use std::io::Cursor;

#[derive(Clone)]
pub(super) enum AfterUpload {
    ClearCaption(Draft),
    SendText(Draft),
}

#[derive(Clone)]
pub(super) struct PendingFile {
    pub job: Upload,
    pub after: Option<AfterUpload>,
    // 临时图片由上传页持有，确认成功或放弃这一批时释放。
    pub directory: Option<Arc<tempfile::TempDir>>,
}

impl From<Upload> for PendingFile {
    fn from(job: Upload) -> Self {
        Self {
            job,
            directory: None,
            after: None,
        }
    }
}

const PNG_PREFIX: &str = "data:image/png;base64,";

pub(super) fn image_uri(png: &[u8]) -> String {
    format!("{PNG_PREFIX}{}", STANDARD.encode(png))
}

pub fn image_pixels(uri: &str) -> Option<(u32, u32, Vec<u8>)> {
    let data = STANDARD.decode(uri.strip_prefix(PNG_PREFIX)?).ok()?;
    let reader = image::ImageReader::with_format(Cursor::new(&data), ImageFormat::Png);
    let (w, h) = reader.into_dimensions().ok()?;
    if w > 480 || h > 320 {
        return None;
    }
    let decoded = image::load_from_memory_with_format(&data, ImageFormat::Png).ok()?;
    Some((w, h, decoded.into_rgba8().into_raw()))
}

impl Chat {
    // 各窗口框架由不同的事件循环驱动，文件选择、音频与网络任务都不能占用 UI 线程。
    pub(super) fn media_task<F, T: Send + Sync + 'static>(
        &mut self,
        interactive: bool,
        task: impl FnOnce(Arc<Transfer>) -> F + Send + 'static,
        success: impl FnOnce(&mut Chat, T) + Send + Sync + 'static,
    ) where
        F: Future<Output = Result<T, String>> + 'static,
    {
        let Some(session) = &self.session else { return };
        let transfer = match session.client.transfer() {
            Ok(x) => Arc::new(x),
            Err(e) => return self.tool_error(e),
        };
        let (mut tx, result) = oneshot::channel();
        let worker = std::thread::Builder::new()
            .name("chat-media".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(_) => {
                        let _ = tx.send(Err("无法启动媒体任务".into()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    tokio::select! {
                        biased;
                        _=tx.closed()=>{},
                        outcome=task(transfer)=>{let _=tx.send(outcome);}
                    }
                });
            });
        if worker.is_err() {
            return self.tool_error("无法启动媒体任务");
        }
        self.wait_for(result, success, interactive);
    }

    pub(super) fn transfer_task<F>(
        &mut self,
        interactive: bool,
        task: impl FnOnce(Arc<Transfer>) -> F + Send + 'static,
        success: &'static str,
    ) where
        F: Future<Output = Result<Option<Value>, String>> + 'static,
    {
        self.media_task(
            interactive,
            move |t| async move { task(t).await },
            move |c, value| {
                if let Some(value) = value {
                    if value["conversation"].is_i64() && value["id"].is_i64() {
                        c.incoming(&value);
                    }
                    c.tool_done(success);
                }
            },
        );
    }

    pub(super) fn pick_avatar(&mut self, group: Option<i64>) {
        let target = group
            .map(Avatar::Group)
            .unwrap_or(Avatar::User(self.state.user));
        self.transfer_task(
            false,
            move |t| async move {
                avatar::edit(t, target)
                    .await
                    .map(|revision| revision.map(Value::from))
            },
            "头像已更新",
        );
    }

    pub(super) fn show_avatar(&mut self, target: Avatar, revision: i64) {
        self.media_task(
            false,
            move |t| async move {
                let picture = t.avatar(target, revision).await?;
                if picture.data.is_empty() {
                    return Err("暂未设置头像".into());
                }
                let thumbnail = avatar::thumbnail(&picture.data, 256)?;
                let mut png = Cursor::new(Vec::new());
                thumbnail
                    .write_to(&mut png, ImageFormat::Png)
                    .map_err(|_| "头像解码失败")?;
                Ok(png.into_inner())
            },
            |c, bytes| {
                let mut page = Page::new("头像");
                page.image("头像", &bytes);
                c.show_tool(page);
            },
        );
    }

    pub(super) fn send_media(&mut self, reply: i64) {
        let room = self.state.active;
        let mut p = Page::new("文件与语音");
        p.note("发送至", &self.state.title);
        let caption = p.field("文件说明（选填）", "");
        p.button(
            "选择文件",
            "最多 20 个，说明随第一个文件发送",
            move |c, f| {
                if !c.state.writable {
                    return c.tool_error("当前无法发言");
                }
                let caption = match chat_client::attachment_caption(&f[caption]) {
                    Ok(text) => text.map(str::to_owned),
                    Err(error) => return c.tool_error(error),
                };
                c.media_task(
                    false,
                    move |_| async move {
                        let Some(files) = rfd::AsyncFileDialog::new().pick_files().await else {
                            return Ok(Vec::new());
                        };
                        if files.len() > 20 {
                            return Err("一次最多选择 20 个文件".into());
                        }
                        let mut jobs = Vec::new();
                        let mut caption = caption;
                        for file in files {
                            jobs.push(PendingFile::from(
                                Upload::prepare(room, reply, file.path(), caption.take()).await?,
                            ));
                        }
                        Ok(jobs)
                    },
                    |c, jobs| {
                        if jobs.is_empty() {
                            return;
                        }
                        let mut p = Page::new("确认发送文件");
                        p.note("发送至", &c.state.title);
                        for PendingFile { job, .. } in &jobs {
                            p.note(&job.filename, format!("{} 字节", job.size));
                        }
                        p.button(
                            format!("发送 {} 个文件", jobs.len()),
                            "",
                            move |c, _| c.upload_batch(jobs.clone().into()),
                        );
                        c.show_tool(p);
                    },
                );
            },
        );
        self.picture_controls(&mut p, room, reply, caption);
        p.button(
            "开始录音",
            "至少 1 秒，最长 10 分钟",
            move |c, _| c.record(room, reply),
        );
        self.show_tool(p);
    }

    pub(super) fn resume_upload(&mut self, job: Upload) {
        self.upload_batch([job.into()].into());
    }

    pub(super) fn can_send_after_upload(&self, draft: &Draft) -> bool {
        self.state.online
            && self.state.active == draft.conversation
            && self.state.writable
            && self.drafts.get(draft.conversation) == Some(draft)
            && (!draft.mention_all
                || self
                    .state
                    .rooms
                    .iter()
                    .any(|r| r.id == draft.conversation && r.manager))
    }

    pub(super) fn upload_batch(&mut self, mut jobs: std::collections::VecDeque<PendingFile>) {
        let Some(PendingFile { job, directory, .. }) = jobs.front() else {
            return self.tool_done("文件已发送");
        };
        if !writable(self, job.conversation) {
            return self.tool_error("目标会话当前无法发言");
        }
        let id = job.id;
        let mut p = Page::new("正在上传");
        p.note(
            &job.filename,
            format!("{} 字节 · 后续 {} 个文件", job.size, jobs.len() - 1),
        );
        p.note(
            "返回或关闭可停止上传",
            if directory.is_some() {
                "离开本页会丢弃尚未发送的临时图片。"
            } else {
                "已开始的文件可从发件箱继续上传，未开始的文件需要重新选择。"
            },
        );
        let retry = jobs.clone();
        p.button("失败后重试", "从当前文件继续", move |c, _| {
            c.upload_batch(retry.clone())
        });
        let PendingFile {
            job,
            directory,
            after,
        } = jobs.pop_front().unwrap();
        self.replace_tool(p);
        self.media_task(
            false,
            move |t| async move {
                let _directory = directory;
                t.resume(job).await
            },
            move |c, receipt| {
                c.incoming(&receipt);
                match after {
                    Some(AfterUpload::ClearCaption(sent)) => c.finish_caption(&sent),
                    Some(AfterUpload::SendText(text)) => {
                        let status = if !c.can_send_after_upload(&text) {
                            "图片已发送，草稿或权限已变化，未发送正文"
                        } else if c.queue_draft(text) {
                            "图片已发送，正文已加入发件箱"
                        } else {
                            "图片已发送，正文入队失败，请从输入框重试"
                        };
                        return c.tool_done(status);
                    }
                    None => {}
                }
                c.upload_batch(jobs);
            },
        );
        if self.state.tools.busy {
            self.tools.upload = Some(id);
        }
    }

    fn record(&mut self, room: i64, reply: i64) {
        if !self.state.writable {
            return self.tool_error("当前无法发言");
        }
        let mut p = Page::new("正在录音");
        let (stop, rx) = oneshot::channel();
        let stop = std::sync::Mutex::new(Some(stop));
        p.note("返回可取消录音", &self.state.title);
        p.button("结束并发送", "", move |c, _| {
            if !c.state.writable {
                return c.tool_error("当前无法发言");
            }
            if let Some(stop) = stop.lock().unwrap().take()
                && stop.send(()).is_ok()
            {
                c.state.tools.busy = true;
            } else {
                c.tool_error("录音已结束，请返回重试");
            }
        });
        self.show_tool(p);
        self.transfer_task(
            true,
            move |t| async move { voice::record(t, room, reply, rx).await.map(Some) },
            "语音已发送",
        );
    }

    pub(super) fn attachment(&mut self, v: &Value) {
        let (Some(room), Some(id)) = (v["conversation"].as_i64(), v["id"].as_i64()) else {
            return self.tool_error("附件位置无效");
        };
        let position = v["position"].as_i64();
        let file = &v["attachment"];
        let name = file["filename"].as_str().unwrap_or("附件");
        let mut p = Page::new("附件");
        p.note(
            name,
            format!("{} 字节", file["size"].as_u64().unwrap_or_default()),
        );
        if matches!(
            file["media_type"].as_str(),
            Some("image/png" | "image/jpeg")
        ) {
            p.button("预览图片", "", move |c, _| {
                c.media_task(
                    false,
                    move |t| async move {
                        let dir = tempfile::tempdir().map_err(|_| "无法创建预览目录")?;
                        let path = dir.path().join("image");
                        t.download_item(room, id, position, &path, 32 * 1024 * 1024)
                            .await?;
                        let view = picture::Preview::new(chat_ui_media::decode_picture(&path)?);
                        let png = view.render()?;
                        Ok((view, png))
                    },
                    |c, (view, png)| c.show_tool(view.page(png)),
                );
            });
        }
        if file["voice"].is_object() && position.is_none() {
            p.button("播放语音", "", move |c, _| {
                let (pause, rx) = watch::channel(false);
                let mut player = Page::new("播放语音");
                player.button("暂停或继续", "返回可停止播放", move |_, _| {
                    pause.send_modify(|v| *v = !*v)
                });
                c.show_tool(player);
                c.transfer_task(
                    true,
                    move |t| async move {
                        voice::play(t, room, id, rx).await?;
                        Ok(Some(Value::Bool(true)))
                    },
                    "播放结束",
                );
            });
        }
        let source = chat_client::DownloadSource {
            conversation: room,
            message: id,
            item: position,
        };
        Self::download_controls(&mut p, source, name);
        self.show_tool(p);
    }
}
