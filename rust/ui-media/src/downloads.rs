//! 每个登录会话拥有一个下载列表。工作线程只写临时文件，列表接收校验结果后才替换目标文件。
mod worker;

use chat_client::{Client, DownloadSource};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use worker::Worker;

pub async fn choose_path(name: &str) -> Option<PathBuf> {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !matches!(*n, "" | "." | "..") && !n.contains([':', '\0']))
        .unwrap_or("附件");
    rfd::AsyncFileDialog::new()
        .set_file_name(name)
        .save_file()
        .await
        .map(|file| file.path().to_owned())
}

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    inode: (u64, u64),
}

fn stamp(path: &Path) -> Result<Option<Stamp>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => meta,
        Ok(_) => return Err("请选择普通文件，不能覆盖目录或符号链接".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("无法检查保存位置".into()),
    };
    Ok(Some(Stamp {
        size: meta.len(),
        modified: meta.modified().map_err(|_| "无法检查修改时间")?,
        #[cfg(unix)]
        inode: {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        },
    }))
}

fn target(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .ok_or("无效的保存位置")?
        .canonicalize()
        .map_err(|_| "无法定位下载目录")?;
    Ok(parent.join(path.file_name().ok_or("无效的文件名")?))
}

fn publish(
    file: tempfile::TempPath,
    path: &Path,
    original: Option<&Stamp>,
) -> Result<Stamp, String> {
    if target(path)? != path || stamp(path)?.as_ref() != original {
        return Err("保存位置发生变化，请重试".into());
    }
    let verified = stamp(&file)?.ok_or("未找到下载临时文件")?;
    if original.is_some() {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    }
    .map_err(|_| "无法保存到所选位置")?;
    Ok(verified)
}

enum State {
    Running {
        worker: Worker,
        original: Option<Stamp>,
        progress: Option<(u64, u64)>,
    },
    Overwrite(Stamp),
    Complete(Stamp),
    Failed(String),
    Cancelled,
    Replaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Cancel,
    Retry,
    Replace,
    Open,
    Reveal,
    Dismiss,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cancel => "取消下载",
            Self::Retry => "重试下载",
            Self::Replace => "确认覆盖",
            Self::Open => "打开文件",
            Self::Reveal => "打开所在目录",
            Self::Dismiss => "移除记录",
        }
    }
}

pub struct Task {
    pub id: u64,
    pub source: DownloadSource,
    pub path: PathBuf,
    state: State,
}

impl Task {
    pub fn description(&self) -> String {
        match &self.state {
            State::Running {
                progress: Some((n, total)),
                ..
            } => {
                if n == total {
                    "正在校验文件".into()
                } else {
                    format!("下载中 {}% · {n} / {total} 字节", n * 100 / total)
                }
            }
            State::Running { .. } => "正在申请下载…".into(),
            State::Overwrite(_) => "文件已存在，是否覆盖？".into(),
            State::Complete(_) => "已完成".into(),
            State::Failed(reason) => format!("下载失败 · {reason}"),
            State::Cancelled => "已取消".into(),
            State::Replaced => "原文件已被替换或移除".into(),
        }
    }

    pub fn actions(&self) -> &'static [Action] {
        use Action::*;
        match self.state {
            State::Running { .. } => &[Cancel],
            State::Overwrite(_) => &[Replace, Cancel],
            State::Complete(_) => &[Open, Reveal, Dismiss],
            State::Failed(_) | State::Cancelled => &[Retry, Dismiss],
            State::Replaced => &[Reveal, Dismiss],
        }
    }

    fn running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }
}

#[derive(Default)]
pub struct Downloads {
    tasks: Vec<Task>,
    next: u64,
}

impl Downloads {
    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().rev()
    }

    pub fn running(&self) -> bool {
        self.tasks.iter().any(Task::running)
    }

    fn check_path(&self, path: &Path) -> Result<(), String> {
        if self.tasks.iter().any(|t| t.running() && t.path == path) {
            return Err("已有下载正在使用此保存位置".into());
        }
        Ok(())
    }

    fn start(
        &self,
        client: &Client,
        source: DownloadSource,
        path: &Path,
        original: Option<Stamp>,
    ) -> Result<State, String> {
        self.check_path(path)?;
        if self.tasks.iter().filter(|t| t.running()).count() >= 8 {
            return Err("同时下载的文件过多，请稍后重试".into());
        }
        let worker = Worker::start(client.transfer()?, source, path.to_owned())?;
        Ok(State::Running {
            worker,
            original,
            progress: None,
        })
    }

    pub fn save(
        &mut self,
        client: &Client,
        source: DownloadSource,
        path: &Path,
    ) -> Result<(), String> {
        let path = target(path)?;
        let state = self.start(client, source, &path, stamp(&path)?)?;
        self.next += 1;
        self.tasks.push(Task {
            id: self.next,
            path,
            source,
            state,
        });
        Ok(())
    }

    pub fn perform(&mut self, client: &Client, id: u64, action: Action) -> Result<(), String> {
        let Some(i) = self
            .tasks
            .iter()
            .position(|t| t.id == id && t.actions().contains(&action))
        else {
            return Err("下载任务已更新".into());
        };
        let task = &self.tasks[i];
        let path = &task.path;
        match action {
            Action::Cancel => self.tasks[i].state = State::Cancelled,
            Action::Dismiss => {
                self.tasks.remove(i);
            }
            Action::Retry | Action::Replace => {
                self.check_path(path)?;
                self.tasks[i].state = match stamp(path)? {
                    Some(existing) if !matches!(&task.state, State::Overwrite(previous) if *previous == existing) => {
                        State::Overwrite(existing)
                    }
                    original => self.start(client, task.source, path, original)?,
                };
            }
            Action::Open => {
                self.check_path(path)?;
                if !matches!(&task.state, State::Complete(saved) if stamp(path)?.as_ref() == Some(saved))
                {
                    self.tasks[i].state = State::Replaced;
                    return Err("原文件已被替换或移除".into());
                }
                open::that_detached(path).map_err(|_| "无法打开文件")?;
            }
            Action::Reveal => {
                open::that_detached(path.parent().ok_or("保存位置无效")?)
                    .map_err(|_| "无法打开所在目录")?;
            }
        }
        Ok(())
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.tasks.len() {
            let task = &mut self.tasks[i];
            let State::Running {
                worker,
                original,
                progress,
            } = &mut task.state
            else {
                continue;
            };
            let Some(done) = worker.poll() else {
                let next = worker.progress();
                changed |= *progress != next;
                *progress = next;
                continue;
            };
            changed = true;
            match done.and_then(|file| publish(file, &task.path, original.as_ref())) {
                Ok(saved) => {
                    task.state = State::Complete(saved);
                    let id = task.id;
                    let path = task.path.clone();
                    for other in &mut self.tasks {
                        if other.id != id
                            && other.path == path
                            && matches!(other.state, State::Complete(_))
                        {
                            other.state = State::Replaced;
                        }
                    }
                }
                Err(error) => task.state = State::Failed(error),
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervening_writes_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("目标");
        let file = || {
            let temp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            fs::write(temp.path(), b"verified").unwrap();
            temp.into_temp_path()
        };
        fs::write(&path, b"created").unwrap();
        assert!(publish(file(), &path, None).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"created");
        let original = stamp(&path).unwrap().unwrap();
        fs::write(&path, b"changed during download").unwrap();
        assert!(publish(file(), &path, Some(&original)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"changed during download");
        publish(file(), &path, stamp(&path).unwrap().as_ref()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"verified");
    }

    #[cfg(unix)]
    #[test]
    fn alias_directories_share_a_destination_and_link_targets_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("目录别名");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        assert_eq!(
            target(&link.join("a")).unwrap(),
            target(&dir.path().join("a")).unwrap()
        );
        assert!(stamp(&link).is_err());
    }
}
