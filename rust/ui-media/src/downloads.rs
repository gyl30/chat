//! 每个登录会话拥有一个下载列表。工作线程只写临时文件，列表接收校验结果后才替换目标文件。
mod worker;

use crate::size_text;
use chat_client::{Client, DownloadSource};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use worker::Worker;

pub async fn choose_path(name: &str) -> Option<PathBuf> {
    let folder = directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(Path::to_owned))
        .unwrap_or_default();
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !matches!(*n, "" | "." | "..") && !n.contains([':', '\0']))
        .unwrap_or("附件");
    rfd::AsyncFileDialog::new()
        .set_title("保存文件")
        .set_directory(folder)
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

fn publish(file: tempfile::TempPath, path: &Path, original: Option<&Stamp>) -> Result<(), String> {
    if target(path)? != path || stamp(path)?.as_ref() != original {
        return Err("保存位置发生变化，请重试".into());
    }
    if original.is_some() {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    }
    .map_err(|_| "无法保存到所选位置".into())
}

enum State {
    Running {
        worker: Worker,
        original: Option<Stamp>,
        progress: Option<(u64, u64)>,
    },
    Complete,
    Failed(String),
    Cancelled,
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// 下载授权返回之前没有进度。
    Running(Option<(u64, u64)>),
    Complete,
    Failed(String),
    Cancelled,
    Replaced,
}

pub struct Task {
    pub id: u64,
    pub source: DownloadSource,
    pub path: PathBuf,
    state: State,
}

impl Task {
    pub fn status(&self) -> Status {
        match &self.state {
            State::Running { progress, .. } => Status::Running(*progress),
            State::Complete => Status::Complete,
            State::Failed(reason) => Status::Failed(reason.clone()),
            State::Cancelled => Status::Cancelled,
            State::Replaced => Status::Replaced,
        }
    }

    pub fn description(&self) -> String {
        match &self.state {
            State::Running {
                progress: Some((done, total)),
                ..
            } => format!(
                "下载中 · {} / {}",
                size_text(*done, 2),
                size_text(*total, 2)
            ),
            State::Running { .. } => "正在申请下载…".into(),
            State::Complete => "已完成".into(),
            State::Failed(reason) => format!("失败：{reason}"),
            State::Cancelled => "已取消".into(),
            State::Replaced => "已被其他下载覆盖".into(),
        }
    }

    pub fn running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }
}

#[derive(Default)]
pub struct Downloads {
    tasks: Vec<Task>,
    /// 下载完成后要打开的任务。
    opening: Vec<u64>,
    next: u64,
}

impl Downloads {
    pub fn of(&self, source: DownloadSource) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |t| t.source == source)
    }

    /// 决定附件显示状态的任务：正在下载的优先，否则取最后一个没有被覆盖的。
    pub fn primary(&self, source: DownloadSource) -> Option<&Task> {
        self.of(source).find(|t| t.running()).or_else(|| {
            self.of(source)
                .filter(|t| !matches!(t.state, State::Replaced))
                .last()
        })
    }

    pub fn summary(&self, source: DownloadSource) -> String {
        self.of(source)
            .map(Task::description)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn task(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn running(&self) -> bool {
        self.tasks.iter().any(Task::running)
    }

    pub fn busy(&self, path: &Path) -> bool {
        self.tasks.iter().any(|t| t.running() && t.path == path)
    }

    fn start(&self, client: &Client, source: DownloadSource, path: &Path) -> Result<State, String> {
        if self.busy(path) {
            return Err("已有下载正在使用此保存位置".into());
        }
        let original = stamp(path)?;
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
    ) -> Result<u64, String> {
        let path = target(path)?;
        let state = self.start(client, source, &path)?;
        self.next += 1;
        self.tasks.push(Task {
            id: self.next,
            path,
            source,
            state,
        });
        Ok(self.next)
    }

    /// 重新下载到原来的位置，覆盖已有文件前由调用方确认。
    pub fn retry(&mut self, client: &Client, id: u64) -> Result<(), String> {
        let Some(i) = self.tasks.iter().position(|t| t.id == id && !t.running()) else {
            return Ok(());
        };
        let state = self.start(client, self.tasks[i].source, &self.tasks[i].path)?;
        self.tasks[i].state = state;
        Ok(())
    }

    pub fn cancel(&mut self, id: u64) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == id && t.running()) {
            task.state = State::Cancelled;
        }
    }

    pub fn open(&self, id: u64) -> Result<(), String> {
        match self.task(id) {
            Some(task) => {
                open::that_detached(&task.path).map_err(|_| "文件已保存，系统未能打开它".to_owned())
            }
            None => Ok(()),
        }
    }

    pub fn open_when_done(&mut self, id: u64) {
        self.opening.push(id);
    }

    /// 取出要打开并且已经完成的任务，失败和取消的不再打开。
    pub fn take_finished(&mut self) -> Vec<u64> {
        let opening = std::mem::take(&mut self.opening);
        let (waiting, ended) = opening
            .into_iter()
            .partition(|&id| self.task(id).is_some_and(Task::running));
        self.opening = waiting;
        let complete = |id: &u64| {
            self.task(*id)
                .is_some_and(|task| matches!(task.state, State::Complete))
        };
        let ended: Vec<u64> = ended;
        ended.into_iter().filter(complete).collect()
    }

    pub fn reveal(&self, id: u64) -> Result<(), String> {
        match self.task(id).and_then(|task| task.path.parent()) {
            Some(folder) => {
                open::that_detached(folder).map_err(|_| "系统未能打开所在目录".to_owned())
            }
            None => Ok(()),
        }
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
                Ok(()) => {
                    task.state = State::Complete;
                    let id = task.id;
                    let path = task.path.clone();
                    for other in &mut self.tasks {
                        if other.id != id
                            && other.path == path
                            && matches!(other.state, State::Complete)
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
        let path = target(&dir.path().join("目标")).unwrap();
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
