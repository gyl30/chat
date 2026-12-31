use super::*;
use iced::futures::SinkExt;
use std::collections::VecDeque;
use tokio::sync::oneshot;

/// 同时进行的上传数量，其余按加入顺序等待。
const SLOTS: usize = 2;
const LOST_CONNECTION: &str = "连接已断开，上传已暂停";

/// 准备上传的一个文件。
pub(super) struct Source {
    pub path: PathBuf,
    pub caption: Option<String>,
    pub directory: Option<Arc<tempfile::TempDir>>,
    pub thumbnail: Option<Handle>,
}

impl Source {
    pub fn file(path: PathBuf) -> Self {
        Self {
            path,
            caption: None,
            directory: None,
            thumbnail: None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    pub job: Upload,
    pub directory: Option<Arc<tempfile::TempDir>>,
    pub thumbnail: Option<Handle>,
}

struct Flight {
    _task: iced::task::Handle,
    /// 轮到它发出消息时触发，触发之前只上传内容。
    turn: Option<oneshot::Sender<()>>,
    /// 服务器接受任务之后才有已确认的字节数。
    confirmed: Option<u64>,
}

/// 发送中的附件。`stored` 来自本地数据库，`waiting` 还没有写入数据库。
#[derive(Default)]
pub(crate) struct Uploads {
    stored: Vec<Upload>,
    waiting: Vec<Upload>,
    queue: VecDeque<i64>,
    /// 等待或正在上传的附件，按开始的先后排列。暂停或失败后离开，不耽误后面的附件。
    turns: Vec<i64>,
    flights: HashMap<i64, Flight>,
    notes: HashMap<i64, String>,
    directories: HashMap<i64, Arc<tempfile::TempDir>>,
    /// 不能生成缩略图的附件记为 None。
    thumbnails: HashMap<i64, Option<Handle>>,
}

#[derive(Clone, Debug)]
pub(crate) enum UploadAction {
    Prepared(i64, Vec<Prepared>, Vec<String>),
    Progress(i64, u64),
    Sent(i64, Result<Value, String>),
    Thumbnail(i64, Option<Handle>),
    Resume(i64),
    Pause(i64),
    Cancel(i64),
}

impl Uploads {
    fn all(&self) -> impl Iterator<Item = &Upload> {
        self.stored.iter().chain(&self.waiting)
    }

    fn get(&self, id: i64) -> Option<&Upload> {
        self.all().find(|job| job.id == id)
    }

    pub fn room(&self, id: i64) -> Option<i64> {
        self.get(id).map(|job| job.conversation)
    }

    pub fn rooms(&self) -> BTreeSet<i64> {
        self.all().map(|job| job.conversation).collect()
    }

    fn active(&self, id: i64) -> bool {
        self.turns.contains(&id)
    }

    fn enqueue(&mut self, id: i64) {
        self.queue.push_back(id);
        self.turns.push(id);
    }

    /// 上传结束后让出位置，返回之前是否正在上传。
    fn leave(&mut self, id: i64) -> bool {
        self.turns.retain(|active| *active != id);
        self.flights.remove(&id).is_some()
    }

    /// 每个会话中排在最前的附件可以发出消息。
    fn pass_turns(&mut self) {
        let mut rooms = BTreeSet::new();
        for id in self.turns.clone() {
            let first = self.room(id).is_none_or(|room| rooms.insert(room));
            if let Some(flight) = self.flights.get_mut(&id).filter(|_| first)
                && let Some(turn) = flight.turn.take()
            {
                let _ = turn.send(());
            }
        }
    }

    fn replace(&mut self, stored: Vec<Upload>) {
        self.stored = stored;
        self.waiting
            .retain(|job| !self.stored.iter().any(|stored| stored.id == job.id));
        let known: BTreeSet<i64> = self.all().map(|job| job.id).collect();
        self.directories.retain(|id, _| known.contains(id));
        self.thumbnails.retain(|id, _| known.contains(id));
        self.notes.retain(|id, _| known.contains(id));
    }

    fn insert(&mut self, prepared: Prepared) {
        let id = prepared.job.id;
        if let Some(directory) = prepared.directory {
            self.directories.insert(id, directory);
        }
        if let Some(thumbnail) = prepared.thumbnail {
            self.thumbnails.insert(id, Some(thumbnail));
        }
        if self.get(id).is_none() {
            self.waiting.push(prepared.job);
        }
        self.enqueue(id);
    }

    fn remove(&mut self, id: i64) {
        self.stop(id);
        self.stored.retain(|job| job.id != id);
        self.waiting.retain(|job| job.id != id);
        self.directories.remove(&id);
        self.thumbnails.remove(&id);
        self.notes.remove(&id);
    }

    /// 返回任务是否已经开始向服务器上传。
    fn stop(&mut self, id: i64) -> bool {
        self.queue.retain(|queued| *queued != id);
        self.leave(id)
    }

    fn halt(&mut self) {
        self.flights.clear();
        self.queue.clear();
        for id in self.turns.drain(..) {
            self.notes.insert(id, LOST_CONNECTION.into());
        }
    }

    pub fn outgoing(&self, room: i64) -> Vec<state::Outgoing> {
        let mut rows: Vec<_> = self
            .all()
            .filter(|job| job.conversation == room)
            .map(|job| state::Outgoing {
                id: job.id,
                created: job.created,
                name: job.filename.clone(),
                caption: job.caption.clone().unwrap_or_default(),
                size: job.size,
                picture: self.thumbnails.get(&job.id).cloned().flatten(),
                voice: job.voice(),
                reply_to: job.reply_to,
                phase: self.phase(job),
                note: self.notes.get(&job.id).cloned(),
            })
            .collect();
        rows.sort_by_key(|row| row.created);
        rows
    }

    fn phase(&self, job: &Upload) -> state::Phase {
        match self.flights.get(&job.id) {
            Some(Flight {
                confirmed: Some(done),
                ..
            }) => state::Phase::Running {
                done: *done,
                total: job.size,
            },
            Some(_) => state::Phase::Checking,
            None if self.queue.contains(&job.id) => state::Phase::Checking,
            None => state::Phase::Paused {
                done: job.confirmed,
                total: job.size,
            },
        }
    }
}

fn thumbnail(path: PathBuf) -> Option<Handle> {
    let image = chat_ui_media::decode_picture(&path).ok()?;
    let (width, height) = THUMBNAIL;
    let bounds = (image.width().min(width), image.height().min(height));
    Some(handle(image.thumbnail(bounds.0, bounds.1).into_rgba8()))
}

impl App {
    pub(super) fn queue_sources(
        &mut self,
        room: i64,
        reply: i64,
        sources: Vec<Source>,
    ) -> Task<Action> {
        Task::perform(
            async move {
                let (mut prepared, mut errors) = (Vec::<Prepared>::new(), Vec::new());
                for source in sources {
                    match Upload::prepare(room, reply, &source.path, source.caption).await {
                        Ok(mut job) => {
                            if source.directory.is_some() {
                                job.set_temporary();
                            }
                            // 同一毫秒内加入的附件也按选择的顺序显示。
                            if let Some(last) = prepared.last() {
                                job.created = job.created.max(last.job.created + 1);
                            }
                            prepared.push(Prepared {
                                job,
                                directory: source.directory,
                                thumbnail: source.thumbnail,
                            });
                        }
                        Err(reason) => {
                            errors.push(format!("{}：{reason}", file_name(&source.path)));
                        }
                    }
                }
                (prepared, errors)
            },
            move |(prepared, errors)| {
                Action::Files(FileAction::Upload(UploadAction::Prepared(
                    reply, prepared, errors,
                )))
            },
        )
    }

    pub(super) fn upload_update(&mut self, action: UploadAction) -> Task<Action> {
        match action {
            UploadAction::Prepared(reply, prepared, errors) => {
                return self.enqueue(reply, prepared, errors);
            }
            UploadAction::Progress(id, confirmed) => {
                if let Some(flight) = self.files.uploads.flights.get_mut(&id) {
                    flight.confirmed = Some(confirmed);
                }
            }
            UploadAction::Sent(id, result) => {
                if !self.files.uploads.leave(id) {
                    return Task::none();
                }
                let shown = match result {
                    Ok(message) => {
                        self.files.uploads.remove(id);
                        self.incoming(message)
                    }
                    Err(reason) => {
                        self.files.uploads.notes.insert(id, reason);
                        Task::none()
                    }
                };
                return Task::batch([shown, self.start_uploads()]);
            }
            UploadAction::Thumbnail(id, image) => {
                if self.files.uploads.get(id).is_some() {
                    self.files.uploads.thumbnails.insert(id, image);
                }
            }
            UploadAction::Resume(id) => {
                let uploads = &mut self.files.uploads;
                if uploads.get(id).is_some() && !uploads.active(id) {
                    uploads.notes.remove(&id);
                    uploads.enqueue(id);
                    return self.start_uploads();
                }
            }
            UploadAction::Pause(id) => {
                if self.files.uploads.stop(id) {
                    self.call("pause_attachment", json!({"upload":id}));
                }
                return self.start_uploads();
            }
            UploadAction::Cancel(id) => {
                let stored = self.files.uploads.stored.iter().any(|job| job.id == id);
                if self.files.uploads.stop(id) || stored {
                    self.call("cancel_attachment", json!({"upload":id}));
                } else {
                    self.files.uploads.remove(id);
                }
                return self.start_uploads();
            }
        }
        Task::none()
    }

    fn enqueue(
        &mut self,
        reply: i64,
        prepared: Vec<Prepared>,
        errors: Vec<String>,
    ) -> Task<Action> {
        if !errors.is_empty() {
            self.timeline.status = errors.join("\n");
        }
        let Some(room) = prepared.first().map(|first| first.job.conversation) else {
            return Task::none();
        };
        for item in prepared {
            self.files.uploads.insert(item);
        }
        let mut tasks = vec![self.start_uploads(), self.load_upload_thumbnails()];
        if room == self.timeline.id {
            if reply > 0 && self.drafts.get(&room).is_some_and(|d| d.reply_to == reply) {
                self.change_draft(Action::Reply(0));
            }
            if self.timeline.anchor.is_some() || self.timeline.has_newer {
                self.go_latest();
            }
            tasks.push(self.timeline.latest());
        }
        Task::batch(tasks)
    }

    /// 语音录好并登记之后，与文件走同一条发送路径。
    pub(crate) fn queue_voice(&mut self, job: Upload) -> Task<Action> {
        let reply = job.reply_to;
        let prepared = Prepared {
            job,
            directory: None,
            thumbnail: None,
        };
        self.enqueue(reply, vec![prepared], Vec::new())
    }

    /// 取出下一个可以开始的上传，不能发送的留下原因。
    fn next_upload(&mut self) -> Option<Upload> {
        while self.connected && self.files.uploads.flights.len() < SLOTS {
            let id = self.files.uploads.queue.pop_front()?;
            let Some(job) = self.files.uploads.get(id).cloned() else {
                continue;
            };
            if self.can_post_to(job.conversation) {
                return Some(job);
            }
            let note = self.upload_blocked(job.conversation);
            self.files.uploads.leave(id);
            self.files.uploads.notes.insert(id, note);
        }
        None
    }

    fn start_uploads(&mut self) -> Task<Action> {
        let mut tasks = Vec::new();
        while let Some(client) = self.client.as_ref().filter(|_| self.connected) {
            let transfer = client.transfer();
            let Some(job) = self.next_upload() else {
                break;
            };
            let id = job.id;
            let transfer = match transfer {
                Ok(transfer) => transfer,
                Err(reason) => {
                    self.files.uploads.leave(id);
                    self.files.uploads.notes.insert(id, reason);
                    continue;
                }
            };
            let (turn, ready) = oneshot::channel();
            let events = iced::stream::channel(16, async move |mut events| {
                let mut updates = events.clone();
                let progress = |confirmed| {
                    let _ = updates.try_send(UploadAction::Progress(id, confirmed));
                };
                let ready = async {
                    let _ = ready.await;
                };
                let result = transfer.resume(job, progress, ready).await;
                let _ = events.send(UploadAction::Sent(id, result)).await;
            });
            let (task, handle) = Task::stream(events)
                .map(|action| Action::Files(FileAction::Upload(action)))
                .abortable();
            self.files.uploads.flights.insert(
                id,
                Flight {
                    _task: handle.abort_on_drop(),
                    turn: Some(turn),
                    confirmed: None,
                },
            );
            tasks.push(task);
        }
        self.files.uploads.pass_turns();
        Task::batch(tasks)
    }

    fn upload_blocked(&self, room: i64) -> String {
        match self.posting_reason(room) {
            Some(reason) => format!("{reason}，上传已暂停"),
            None => "会话不可用，上传已暂停".into(),
        }
    }

    /// 发言权限或会话列表变化后，暂停不能再发送的附件。
    pub(crate) fn review_uploads(&mut self) {
        if !self.connected {
            self.files.uploads.halt();
            return;
        }
        let blocked: Vec<(i64, i64)> = self
            .files
            .uploads
            .all()
            .filter(|job| self.files.uploads.active(job.id) && !self.may_send(job.conversation))
            .map(|job| (job.id, job.conversation))
            .collect();
        for (id, room) in blocked {
            let note = self.upload_blocked(room);
            if self.files.uploads.stop(id) {
                self.call("pause_attachment", json!({"upload":id}));
            }
            self.files.uploads.notes.insert(id, note);
        }
    }

    pub(crate) fn uploads_changed(&mut self, stored: Vec<Upload>) -> Task<Action> {
        self.files.uploads.replace(stored);
        self.load_upload_thumbnails()
    }

    fn load_upload_thumbnails(&mut self) -> Task<Action> {
        let uploads = &mut self.files.uploads;
        let wanted: Vec<(i64, PathBuf)> = uploads
            .stored
            .iter()
            .chain(&uploads.waiting)
            .filter(|job| job.voice().is_none() && is_picture(job.path()))
            .filter(|job| !uploads.thumbnails.contains_key(&job.id))
            .map(|job| (job.id, job.path().to_owned()))
            .collect();
        Task::batch(wanted.into_iter().map(|(id, path)| {
            uploads.thumbnails.insert(id, None);
            Task::perform(
                tokio::task::spawn_blocking(move || thumbnail(path)),
                move |image| {
                    let image = image.ok().flatten();
                    Action::Files(FileAction::Upload(UploadAction::Thumbnail(id, image)))
                },
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use state::Phase;

    async fn prepared(room: i64, path: &std::path::Path) -> Prepared {
        Prepared {
            job: Upload::prepare(room, 0, path, None).await.unwrap(),
            directory: None,
            thumbnail: None,
        }
    }

    /// 开始能够开始的上传，返回各自等待发出消息的信号。
    fn launch(app: &mut App) -> Vec<(i64, oneshot::Receiver<()>)> {
        let mut ready = Vec::new();
        while let Some(job) = app.next_upload() {
            let (_, handle) = Task::<()>::none().abortable();
            let (turn, signal) = oneshot::channel();
            let flight = Flight {
                _task: handle.abort_on_drop(),
                turn: Some(turn),
                confirmed: None,
            };
            app.files.uploads.flights.insert(job.id, flight);
            ready.push((job.id, signal));
        }
        app.files.uploads.pass_turns();
        ready
    }

    #[tokio::test]
    async fn attachments_are_sent_in_order_and_a_paused_one_does_not_hold_the_rest() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data.conversations = vec![
            json!({"kind":"group","id":3}),
            json!({"kind":"group","id":4}),
        ];
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut ids = Vec::new();
        for room in [3, 3, 4, 3] {
            let item = prepared(room, file.path()).await;
            ids.push(item.job.id);
            app.files.uploads.insert(item);
        }
        let mut flying = launch(&mut app);
        assert_eq!(flying.len(), 2);
        assert!(flying[0].1.try_recv().is_ok());
        assert!(flying[1].1.try_recv().is_err(), "后面的附件先发出了消息");

        // 第一个失败，第二个随即可以发出；另一会话的附件不必等待。
        let failed = UploadAction::Sent(ids[0], Err("分片上传失败".into()));
        let _ = app.upload_update(failed);
        assert!(flying[1].1.try_recv().is_ok());
        let mut other = launch(&mut app).remove(0);
        assert_eq!(other.0, ids[2]);
        assert!(other.1.try_recv().is_ok());

        // 继续上传的附件排到末尾。
        app.files.uploads.enqueue(ids[0]);
        assert_eq!(app.files.uploads.turns, [ids[1], ids[2], ids[3], ids[0]]);
        app.files.uploads.stop(ids[1]);
        app.files.uploads.stop(ids[2]);
        let mut flying = launch(&mut app);
        assert!(flying[0].1.try_recv().is_ok() && flying[1].1.try_recv().is_err());
        app.files.uploads.stop(ids[3]);
        app.files.uploads.pass_turns();
        assert!(flying[1].1.try_recv().is_ok());
    }

    #[tokio::test]
    async fn two_uploads_run_and_blocked_rooms_or_a_lost_connection_pause_them() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data.conversations = vec![
            json!({"kind":"group","id":3}),
            json!({"kind":"direct","id":4,"user":7}),
        ];
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"queued").unwrap();
        let mut ids = Vec::new();
        for room in [3, 4, 4] {
            let item = prepared(room, file.path()).await;
            ids.push(item.job.id);
            let _ = app.enqueue(0, vec![item], Vec::new());
        }
        drop(launch(&mut app));
        assert_eq!(app.files.uploads.flights.len(), SLOTS);
        assert_eq!(app.files.uploads.queue, [ids[2]]);

        let _ = app.upload_update(UploadAction::Progress(ids[0], 3));
        let phase = |app: &App, room, id| {
            let rows = app.files.uploads.outgoing(room);
            let row = rows.iter().find(|row| row.id == id).unwrap();
            (row.phase.clone(), row.note.clone())
        };
        assert_eq!(
            phase(&app, 3, ids[0]),
            (Phase::Running { done: 3, total: 6 }, None)
        );
        assert_eq!(phase(&app, 4, ids[2]).0, Phase::Checking);

        app.data.conversations[0]["group_muted"] = true.into();
        app.review_uploads();
        assert_eq!(
            phase(&app, 3, ids[0]).1.as_deref(),
            Some("群聊已开启全员禁言，上传已暂停")
        );
        assert_eq!(app.next_upload().map(|job| job.id), Some(ids[2]));
        app.files.uploads.queue.push_back(ids[2]);
        app.connected = false;
        app.review_uploads();
        assert!(app.files.uploads.flights.is_empty() && app.files.uploads.queue.is_empty());
        assert_eq!(phase(&app, 4, ids[2]).1.as_deref(), Some(LOST_CONNECTION));

        let _ = app.upload_update(UploadAction::Cancel(ids[2]));
        assert!(app.files.uploads.get(ids[2]).is_none());
    }
}
