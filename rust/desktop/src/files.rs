mod preview;
mod staging;
use super::*;
use crate::view::{Ui, clip, hint, link};
use chat_client::{DownloadSource, Upload};
use chat_ui_media::downloads::{self, Downloads};
use iced::{
    Center,
    widget::{column, row, space},
};
use staging::Item;
use std::{collections::VecDeque, path::PathBuf, sync::Arc};

#[derive(Default)]
pub(super) struct Files {
    pub uploads: Vec<Upload>,
    pub downloads: Downloads,
    pub caption: String,
    pub picture: Option<iced::widget::image::Handle>,
    staged: Vec<Item>,
    parked: HashMap<i64, (Vec<Item>, String)>,
    temporary: HashMap<i64, Arc<tempfile::TempDir>>,
    queue: VecDeque<Upload>,
    picture_drafts: HashMap<i64, Draft>,
    active: Option<(Operation, iced::task::Handle)>,
}

#[derive(PartialEq)]
struct Paste {
    room: i64,
    edited: i64,
    send: bool,
}

#[derive(PartialEq)]
enum Operation {
    Select,
    Picture(i64),
    PastedText(Paste),
    Upload(i64),
    Preview(i64),
    Choose(DownloadSource),
}

#[derive(Clone, Debug)]
pub(super) enum FileAction {
    Pick,
    Paste(bool),
    Drop(PathBuf),
    Staged(i64, bool, Result<Vec<Item>, String>),
    Discard,
    ClearQueue,
    ContinueQueue,
    Unstage(usize),
    Confirm,
    Prepared(Option<Draft>, Result<Vec<(Upload, Item)>, String>),
    Resume(i64),
    Pause(i64),
    Cancel(i64),
    Download(i64, Option<i64>),
    Preview(i64, Option<i64>),
    Previewed(i64, i64, Result<iced::widget::image::Handle, String>),
    ClosePreview,
    Abort,
    Sent(i64, Result<Value, String>),
    Destination(DownloadSource, Option<PathBuf>),
    Manage(u64, downloads::Action),
}

impl Files {
    pub(super) fn cancelled(&mut self, id: i64) {
        self.temporary.remove(&id);
        self.picture_drafts.remove(&id);
    }

    pub(super) fn pasted_text(&mut self, draft: &Draft) {
        if let Some((operation, _)) = &mut self.active
            && *operation == Operation::Picture(draft.conversation)
        {
            *operation = Operation::PastedText(Paste {
                room: draft.conversation,
                edited: draft.edited,
                send: false,
            });
        }
    }

    pub(super) fn defer_send(&mut self, room: i64, current: Option<&Draft>) -> bool {
        if let Some((Operation::PastedText(paste), _)) = &mut self.active
            && paste.room == room
        {
            paste.send = current.is_some_and(|draft| draft.edited == paste.edited);
            return true;
        }
        self.active(Operation::Picture(room))
            || current.is_some_and(|draft| self.picture_drafts.values().any(|d| d == draft))
    }

    pub(crate) fn busy(&self) -> bool {
        self.active.is_some()
    }
    fn start(&mut self, operation: Operation, task: Task<FileAction>) -> Task<Action> {
        let (task, handle) = task.abortable();
        self.active = Some((operation, handle.abort_on_drop()));
        task.map(Action::Files)
    }

    fn active(&self, op: Operation) -> bool {
        self.active.as_ref().is_some_and(|(a, _)| a == &op)
    }
}

impl App {
    pub(super) fn files_update(&mut self, action: FileAction) -> Task<Action> {
        use FileAction::*;
        let Some(client) = self.client.as_ref() else {
            return Task::none();
        };
        let conversation = self.timeline.id;
        let reply = self.drafts.get(&conversation).map_or(0, |d| d.reply_to);
        if matches!(
            action,
            Download(..) | Preview(..) | Pick | Resume(_) | ContinueQueue | Confirm | Drop(_)
        ) && self.files.active.is_some()
        {
            self.info = "已有文件正在传输".into();
            return Task::none();
        }
        match action {
            Pick => {
                self.info.clear();
                return self.files.start(
                    Operation::Select,
                    Task::perform(
                        async move {
                            let files = rfd::AsyncFileDialog::new()
                                .pick_files()
                                .await
                                .unwrap_or_default();
                            Ok(files
                                .into_iter()
                                .map(|f| Item::path(f.path().into()))
                                .collect())
                        },
                        move |r| Staged(conversation, false, r),
                    ),
                );
            }
            Paste(silent) => return self.prepare_picture(silent, staging::clipboard),
            Drop(path)
                if self.page == Page::Chat && conversation > 0 && !self.media.recording() =>
            {
                if let Err(e) = self.files.add(Item::path(path)) {
                    self.info = e
                }
            }
            Drop(_) => {}
            Staged(id, silent, result) => {
                let previous = self.files.active.take();
                if self.page != Page::Chat || id != conversation {
                    return Task::none();
                }
                match result {
                    Ok(items) => {
                        for item in items {
                            if let Err(e) = self.files.add(item) {
                                self.info = e;
                                break;
                            }
                        }
                    }
                    Err(e) if !silent => self.info = e,
                    Err(_) => {
                        if let Some((Operation::PastedText(paste), _)) = previous
                            && paste.send
                            && paste.room == id
                            && self
                                .drafts
                                .get(&id)
                                .is_some_and(|d| d.edited == paste.edited)
                        {
                            return self.handle(Action::Send);
                        }
                    }
                }
            }
            ContinueQueue => return self.send_next(),
            ClearQueue => {
                while let Some(job) = self.files.queue.pop_front() {
                    self.files.cancelled(job.id);
                }
            }
            Discard => self.files.clear_staging(),
            Unstage(idx) => {
                if idx < self.files.staged.len() {
                    self.files.staged.remove(idx);
                }
                if !self.files.staging() {
                    self.files.caption.clear()
                }
            }
            Confirm if !self.can_post_to(conversation) => {
                self.info = "当前无法发送，请恢复连接或发言权限后重试".into();
            }
            Confirm => {
                let caption_index = self.files.caption_index();
                let items = self.files.staged.clone();
                let draft = self
                    .drafts
                    .get(&conversation)
                    .filter(|d| self.files.pictures_only() && !d.text.trim().is_empty())
                    .cloned();
                let mut caption = match draft.as_ref() {
                    Some(draft) => draft.picture_caption(),
                    None => match chat_client::attachment_caption(&self.files.caption) {
                        Ok(value) => value,
                        Err(error) => {
                            self.info = error.into();
                            return Task::none();
                        }
                    },
                }
                .map(str::to_owned);
                return self.files.start(
                    Operation::Select,
                    Task::perform(
                        async move {
                            let mut prepared = Vec::new();
                            for item in items {
                                let caption = if prepared.len() == caption_index {
                                    caption.take()
                                } else {
                                    None
                                };
                                let mut job =
                                    Upload::prepare(conversation, reply, &item.path, caption)
                                        .await?;
                                if item.temporary.is_some() {
                                    job.set_temporary()
                                }
                                prepared.push((job, item));
                            }
                            Ok(prepared)
                        },
                        move |result| Prepared(draft, result),
                    ),
                );
            }
            Prepared(draft, result) => {
                self.files.active = None;
                match result {
                    Ok(jobs) => {
                        let Some((last, _)) = jobs.last() else {
                            return Task::none();
                        };
                        if !self.can_post_to(last.conversation) {
                            self.info = "当前无法发送，已保留暂存附件".into();
                            return Task::none();
                        }
                        if let Some(draft) = draft {
                            self.files.picture_drafts.insert(last.id, draft);
                        }
                        self.files
                            .finish_staging(conversation, last.conversation, &jobs);
                        for (job, item) in jobs {
                            if let Some(dir) = item.temporary {
                                self.files.temporary.insert(job.id, dir);
                            }
                            self.files.queue.push_back(job);
                        }
                        return self.send_next();
                    }
                    Err(e) => self.info = e,
                }
            }
            Resume(id) => {
                if let Some(job) = self.files.uploads.iter().find(|u| u.id == id).cloned() {
                    return self.send_file(job);
                }
            }
            Pause(id) | Cancel(id) => {
                if self.files.active(Operation::Upload(id)) {
                    self.files.active = None
                }
                if matches!(action, Cancel(_)) {
                    if self.submit(Command::Call("cancel_attachment", json!({"upload":id}))) {
                        self.info = "已停止本地上传".into();
                    }
                    if self.files.active.is_none() {
                        return self.send_next();
                    }
                } else {
                    self.call("pause_attachment", json!({"upload":id}));
                    self.info = "已暂停上传".into()
                }
            }
            ClosePreview => self.files.picture = None,
            Preview(mid, item) => return self.load_preview(conversation, mid, item),
            Previewed(id, mid, result) => {
                if !self.files.active(Operation::Preview(mid)) {
                    return Task::none();
                }
                self.files.active = None;
                self.info.clear();
                if id == conversation {
                    match result {
                        Ok(handle) => self.files.picture = Some(handle),
                        Err(e) => self.info = e,
                    }
                }
            }
            Download(message, item) => {
                let source = DownloadSource {
                    conversation,
                    message,
                    item,
                };
                let name = if let Some(pos) = item {
                    self.bundle
                        .iter()
                        .find(|v| v["position"] == pos)
                        .map(|v| string(&v["filename"]))
                        .unwrap_or_default()
                } else {
                    string(&find(&self.timeline.messages, message)["attachment"]["filename"])
                }
                .to_owned();
                return self.files.start(
                    Operation::Choose(source),
                    Task::perform(
                        async move { downloads::choose_path(&name).await },
                        move |path| Destination(source, path),
                    ),
                );
            }
            Destination(source, path) => {
                if self.files.active(Operation::Choose(source)) {
                    self.files.active = None;
                    if let Some(path) = path {
                        self.info = self
                            .files
                            .downloads
                            .save(client, source, &path)
                            .err()
                            .unwrap_or_default();
                    }
                }
            }
            Manage(id, action) => {
                self.info = self
                    .files
                    .downloads
                    .perform(client, id, action)
                    .err()
                    .unwrap_or_default();
            }
            Abort => {
                if matches!(self.files.active, Some((Operation::Preview(_), _))) {
                    self.files.active = None;
                    self.info = "预览已取消".into()
                }
            }
            Sent(id, result) => {
                if !self.files.active(Operation::Upload(id)) {
                    return Task::none();
                }
                self.files.active = None;
                match result {
                    Ok(message) => {
                        self.info = "文件已发送".into();
                        self.files.temporary.remove(&id);
                        if let Some(draft) = self.files.picture_drafts.remove(&id) {
                            self.finish_picture_draft(draft);
                        }
                        return Task::batch([self.incoming(message), self.send_next()]);
                    }
                    Err(e) => self.info = e,
                }
            }
        }
        Task::none()
    }

    fn next_upload(&self) -> Option<usize> {
        self.files
            .queue
            .iter()
            .position(|job| self.can_post_to(job.conversation))
    }

    fn send_next(&mut self) -> Task<Action> {
        if let Some(job) = self
            .next_upload()
            .and_then(|index| self.files.queue.remove(index))
        {
            return self.send_file(job);
        }
        if !self.files.queue.is_empty() {
            self.info = "上传队列已暂停，恢复连接或发言权限后可继续".into();
        }
        Task::none()
    }

    fn send_file(&mut self, job: Upload) -> Task<Action> {
        let Some(client) = self.client.as_ref() else {
            return Task::none();
        };
        let transfer = match client.transfer() {
            Ok(t) => t,
            Err(e) => {
                self.info = e;
                return Task::none();
            }
        };
        if !self.files.uploads.iter().any(|u| u.id == job.id) {
            self.files.uploads.push(job.clone())
        }
        self.info.clear();
        let id = job.id;
        self.files.start(
            Operation::Upload(id),
            Task::perform(async move { transfer.resume(job).await }, move |result| {
                FileAction::Sent(id, result)
            }),
        )
    }

    pub(super) fn download_rows(&self, message: i64, item: Option<i64>) -> Option<Ui<'static>> {
        let source = DownloadSource {
            conversation: self.timeline.id,
            message,
            item,
        };
        let mut rows = column![].spacing(6);
        let mut any = false;
        for task in self.files.downloads.tasks().filter(|t| t.source == source) {
            any = true;
            rows = rows.push(download_row(task));
        }
        any.then(|| rows.into())
    }

    pub(super) fn file_tasks(&self, conversation: Option<i64>) -> Option<Ui<'_>> {
        let mut tasks = column![].spacing(6);
        let mut any = false;
        if conversation.is_none() {
            for task in self.files.downloads.tasks() {
                tasks = tasks.push(download_row(task));
                any = true;
            }
        }
        if let Some((Operation::Preview(mid), _)) = &self.files.active {
            tasks = tasks.push(
                row![
                    hint(format!("正在预览消息 {mid} 的图片")),
                    space::horizontal(),
                    link("取消预览", Action::Files(FileAction::Abort))
                ]
                .align_y(Center),
            );
            any = true;
        }
        if !self.files.queue.is_empty() {
            any = true;
            let mut actions = row![
                hint(format!("还有 {} 个文件等待上传", self.files.queue.len())),
                space::horizontal()
            ]
            .align_y(Center);
            if !self.files.busy() && self.next_upload().is_some() {
                actions = actions.push(link("继续队列", Action::Files(FileAction::ContinueQueue)));
            }
            tasks = tasks
                .push(actions.push(link("清空等待队列", Action::Files(FileAction::ClearQueue))));
        }
        for job in &self.files.uploads {
            // 语音由录音按钮发送时不受此处控制，避免同一任务重复上传或中途删除录音。
            let recording = job.recording().is_some();
            if conversation.is_some_and(|id| id != job.conversation)
                || (recording && self.media.sending())
            {
                continue;
            }
            any = true;
            let id = job.id;
            let progress = 100 * job.confirmed / job.size.max(1);
            let action = if self.files.active(Operation::Upload(id)) {
                link("暂停", Action::Files(FileAction::Pause(id)))
            } else {
                link("继续", Action::Files(FileAction::Resume(id)))
            };
            tasks = tasks.push(
                row![
                    hint(format!("{}　{}%", clip(&job.filename, 28), progress)),
                    space::horizontal(),
                    action,
                    link(
                        if recording {
                            "删除录音"
                        } else {
                            "取消上传"
                        },
                        Action::Files(FileAction::Cancel(id))
                    )
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        any.then(|| tasks.into())
    }
}

fn download_row(task: &downloads::Task) -> Ui<'static> {
    let mut controls = row![hint(task.description())].spacing(6).align_y(Center);
    for &action in task.actions() {
        controls = controls.push(link(
            action.label(),
            Action::Files(FileAction::Manage(task.id, action)),
        ));
    }
    column![hint(task.path.display().to_string()), controls.wrap()]
        .spacing(3)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn permission_lost_between_uploads_keeps_the_next_file_queued() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data
            .conversations
            .push(json!({"kind":"group","id":3,"group_muted":true}));
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"queued").unwrap();
        let job = Upload::prepare(3, 0, file.path(), None).await.unwrap();
        let id = job.id;
        app.files.queue.push_back(job);
        let _ = app.send_next();
        assert_eq!(app.files.queue.front().map(|j| j.id), Some(id));
        assert!(!app.files.busy());
        assert_eq!(app.next_upload(), None);

        app.data
            .conversations
            .push(json!({"kind":"direct","id":4,"user":7}));
        for room in [4, 4] {
            app.files
                .queue
                .push_back(Upload::prepare(room, 0, file.path(), None).await.unwrap());
        }
        assert_eq!(app.next_upload(), Some(1));
        app.data.conversations[0]["group_muted"] = false.into();
        assert_eq!(app.next_upload(), Some(0));
        app.connected = false;
        assert_eq!(app.next_upload(), None);
    }
}
