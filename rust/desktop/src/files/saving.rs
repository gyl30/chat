use super::*;
use crate::kit::{Entry, Popup, Spot};
use downloads::Status;

#[derive(Clone, Debug)]
pub(crate) enum DownloadAction {
    /// 保存对话框返回的位置，以及下载后是否打开。
    Save(DownloadSource, Option<PathBuf>, bool),
    /// 下载按钮的菜单，列出同一附件的各次下载。
    Menu(DownloadSource, Spot),
    Cancel(u64),
    Retry(u64),
    Overwrite(u64),
    Open(u64),
    Reveal(u64),
}

/// 附件在界面上需要的信息。
pub(super) struct Attachment {
    pub source: DownloadSource,
    pub name: String,
    pub size: u64,
    pub picture: bool,
}

fn saving(action: DownloadAction) -> Action {
    Action::Files(FileAction::Saving(action))
}

impl App {
    /// 消息或合并记录中的附件，消息已不在当前页面时为空。
    pub(super) fn attachment(&self, message: i64, item: Option<i64>) -> Option<Attachment> {
        let source = self.download_source(message, item);
        let records = &self.records;
        let details = match item {
            Some(position) => records.bundle.item(message, position)?,
            None => match records.shared.message(message) {
                Some((_, row)) => &row["attachment"],
                None => &find(&self.timeline.messages, message)["attachment"],
            },
        };
        let name = string(&details["filename"]);
        (!name.is_empty()).then(|| Attachment {
            source,
            name: name.to_owned(),
            size: number(&details["size"]).max(0) as u64,
            picture: string(&details["media_type"]).starts_with("image/"),
        })
    }

    /// 共享内容中的消息不一定属于当前会话。
    pub(super) fn download_source(&self, message: i64, item: Option<i64>) -> DownloadSource {
        let shared = self.records.shared.message(message);
        DownloadSource {
            conversation: shared.map_or(self.timeline.id, |(room, _)| room),
            message,
            item,
        }
    }

    /// 已下载并且仍在原处的文件。
    pub(crate) fn downloaded(&self, message: i64, item: Option<i64>) -> Option<PathBuf> {
        let task = self
            .files
            .downloads
            .primary(self.download_source(message, item))?;
        let ready = task.status() == Status::Complete && task.path.is_file();
        ready.then(|| task.path.clone())
    }

    pub(super) fn activate_file(&mut self, message: i64, item: Option<i64>) -> Task<Action> {
        let Some(attachment) = self.attachment(message, item) else {
            return Task::none();
        };
        let task = self.files.downloads.primary(attachment.source);
        let action = task.and_then(|task| match task.status() {
            Status::Running(_) => Some(DownloadAction::Cancel(task.id)),
            Status::Failed(_) => Some(DownloadAction::Retry(task.id)),
            Status::Complete if task.path.is_file() => Some(DownloadAction::Open(task.id)),
            _ => None,
        });
        match action {
            Some(action) => self.saving_update(action),
            None => self.open_viewer(message, item),
        }
    }

    pub(super) fn choose_destination(
        &mut self,
        message: i64,
        item: Option<i64>,
        open: bool,
    ) -> Task<Action> {
        let Some(attachment) = self.attachment(message, item) else {
            return Task::none();
        };
        let source = attachment.source;
        Task::perform(
            async move { downloads::choose_path(&attachment.name).await },
            move |path| saving(DownloadAction::Save(source, path, open)),
        )
    }

    pub(super) fn saving_update(&mut self, action: DownloadAction) -> Task<Action> {
        let result = match action {
            DownloadAction::Save(_, None, _) => {
                self.viewer_choosing(false);
                Ok(())
            }
            DownloadAction::Save(source, Some(path), open) => {
                let Some(client) = &self.client else {
                    return Task::none();
                };
                let result = self.files.downloads.save(client, source, &path);
                if let (Ok(id), true) = (&result, open) {
                    self.files.downloads.open_when_done(*id);
                }
                self.viewer_saving(source, &result);
                result.map(|_| ())
            }
            DownloadAction::Menu(source, spot) => {
                let menu = self.download_menu(source);
                return Task::done(Popup::below(spot, menu));
            }
            DownloadAction::Cancel(id) => {
                self.files.downloads.cancel(id);
                Ok(())
            }
            DownloadAction::Retry(id) => {
                let task = self.files.downloads.task(id);
                if let Some(task) = task.filter(|task| task.path.exists()) {
                    let text = format!("“{}”已存在，是否覆盖？", task.path.display());
                    self.push_dialog(Dialog::Confirm(Confirm::new(
                        "覆盖文件",
                        text,
                        "覆盖",
                        saving(DownloadAction::Overwrite(id)),
                    )));
                    return Task::none();
                }
                self.retry_download(id)
            }
            DownloadAction::Overwrite(id) => self.retry_download(id),
            DownloadAction::Open(id) => self.files.downloads.open(id),
            DownloadAction::Reveal(id) => self.files.downloads.reveal(id),
        };
        if let Err(reason) = result {
            self.fail(reason);
        }
        self.sync_viewer();
        Task::none()
    }

    /// 打开选择了“保存并打开”而且刚刚下载完的文件。
    pub(crate) fn open_downloaded(&mut self) {
        for id in self.files.downloads.take_finished() {
            if let Err(reason) = self.files.downloads.open(id) {
                self.fail(reason);
            }
        }
    }

    fn retry_download(&mut self, id: u64) -> Result<(), String> {
        match &self.client {
            Some(client) => self.files.downloads.retry(client, id),
            None => Ok(()),
        }
    }

    pub(crate) fn download_menu(&self, source: DownloadSource) -> Vec<Entry> {
        let downloads = &self.files.downloads;
        downloads
            .of(source)
            .map(|task| {
                let id = task.id;
                let free = !downloads.busy(&task.path);
                let reveal = Entry::plain("打开所在目录", saving(DownloadAction::Reveal(id)));
                let entries = match task.status() {
                    Status::Running(_) => {
                        vec![Entry::plain("取消", saving(DownloadAction::Cancel(id)))]
                    }
                    Status::Failed(_) | Status::Cancelled => {
                        vec![Entry::plain("重试", saving(DownloadAction::Retry(id))).enabled(free)]
                    }
                    Status::Complete => vec![
                        Entry::plain("打开文件", saving(DownloadAction::Open(id)))
                            .enabled(free && task.path.is_file()),
                        reveal,
                    ],
                    Status::Replaced => vec![reveal],
                };
                let label = format!("{} · {}", task.path.display(), task.description());
                Entry::submenu(label, entries)
            })
            .collect()
    }
}
