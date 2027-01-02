use super::{Answer, Bot, Task};
use crate::api::Upload;
#[cfg(unix)]
use anyhow::Context;
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::{fmt, fs::File};
use tempfile::TempDir;

#[derive(Debug)]
pub(super) struct Failure(pub String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

#[derive(Deserialize, PartialEq, Eq)]
enum Artifact {
    #[serde(rename = "delivery.zip")]
    Bundle,
    #[serde(rename = "preview.png")]
    Preview,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Event {
    Progress {
        progress: String,
    },
    Done {
        text: String,
        #[serde(default)]
        waiting: bool,
        #[serde(default)]
        files: Vec<Artifact>,
    },
    Error {
        error: String,
    },
}

pub(super) struct Runner {
    pub dir: TempDir,
    pub scratch: TempDir,
    root: File,
    pub progress: String,
    result: Option<Event>,
}

impl Runner {
    pub fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        Ok(Self {
            root: File::open(dir.path())?,
            scratch: tempfile::tempdir()?,
            dir,
            progress: String::new(),
            result: None,
        })
    }

    pub fn push(&mut self, line: &[u8]) -> Result<()> {
        ensure!(self.result.is_none(), "Runner 完成后仍在输出");
        match serde_json::from_slice(line)? {
            Event::Progress { progress } => self.progress = progress,
            terminal => self.result = Some(terminal),
        }
        Ok(())
    }

    pub async fn finish(self, success: bool, bot: &Bot, task: &Task) -> Result<Answer> {
        let Some(Event::Done {
            text,
            waiting,
            files,
        }) = self.result
        else {
            if let Some(Event::Error { error }) = self.result {
                super::check_text(&error)?;
                return Err(Failure(error).into());
            }
            anyhow::bail!("Runner 缺少结果");
        };
        ensure!(success, "Runner 返回失败");
        let answer = Answer {
            text,
            waiting,
            thread_id: None,
        };
        super::check_text(&answer.text)?;
        ensure!(
            task.merge_id().is_none() || (!waiting && files.is_empty()),
            "无效的合并答复"
        );
        ensure!(
            files.len() <= 2 && (files.len() != 2 || files[0] != files[1]),
            "附件重复"
        );
        let staged = tempfile::tempdir()?;
        let mut uploads = vec![];
        for file in files {
            let (name, limit) = match file {
                Artifact::Bundle => ("delivery.zip", 128 * 1024 * 1024),
                Artifact::Preview => ("preview.png", 8 * 1024 * 1024),
            };
            let path = staged.path().join(name);
            stage(&self.root, name, &path, limit)?;
            let upload = Upload {
                conversation: task.origin.conversation(),
                reply_to: Some(task.source_id),
                caption: None,
                key: Some(format!("runner-{}-{name}", task.source_id)),
                path,
            };
            uploads.push((file, upload));
        }
        for (file, upload) in uploads {
            let result = match file {
                Artifact::Bundle => bot.file(upload).await,
                Artifact::Preview => bot.photo(upload).await,
            };
            result.map_err(|_| {
                Failure("附件交付失败。请检查 Bot 上传权限和存储服务后重试。".into())
            })?;
        }
        Ok(answer)
    }
}

#[cfg(unix)]
fn stage(root: &File, name: &str, path: &std::path::Path, limit: u64) -> Result<()> {
    use rustix::fs::{Mode, OFlags, openat};
    use std::{io::Read, os::unix::fs::MetadataExt};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let source = File::from(openat(root, name, flags, Mode::empty())?);
    let info = source.metadata()?;
    ensure!(
        info.is_file() && info.nlink() == 1 && (1..=limit).contains(&info.len()),
        "无效的交付文件"
    );
    let len = std::io::copy(&mut source.take(limit + 1), &mut File::create_new(path)?)?;
    ensure!(len == info.len(), "交付文件已改变");
    Ok(())
}

#[cfg(not(unix))]
fn stage(_: &File, _: &str, _: &std::path::Path, _: u64) -> Result<()> {
    anyhow::bail!("Runner 需要 Unix 进程组")
}

#[cfg(unix)]
pub(super) struct Group(rustix::process::Pid);

#[cfg(unix)]
impl Group {
    pub fn new(child: &tokio::process::Child) -> Result<Self> {
        let pid = child
            .id()
            .and_then(|p| rustix::process::Pid::from_raw(p as i32));
        Ok(Self(pid.context("无法获取 Runner 进程组")?))
    }
}

#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        use rustix::process::{Signal, kill_process_group};
        let _ = kill_process_group(self.0, Signal::KILL);
    }
}
