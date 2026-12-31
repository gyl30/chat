mod avatar;
mod notifications;
mod pictures;
use chat_ui_media::{
    picture_files::PictureFiles,
    thumbnails::{Status, Thumbnails},
    voice,
};

use super::*;
use crate::view::{self, Ui};
use chat_client::{Transfer, media::Avatar};
use iced::widget::{image::Handle, row};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{Semaphore, oneshot, watch};

struct Session {
    id: u64,
    transfer: Arc<Transfer>,
    downloads: Arc<Semaphore>,
}

#[derive(Default)]
enum Sound {
    #[default]
    Idle,
    Recording {
        since: Instant,
        end: oneshot::Sender<()>,
    },
    Sending,
    Playing {
        message: i64,
        pause: watch::Sender<bool>,
    },
}

#[derive(Default)]
pub(super) struct Media {
    session: Option<Session>,
    avatars: avatar::Avatars,
    pictures: Thumbnails<Handle>,
    /// 登录期间只用一份，断线前开始的下载也遵守之后的删除。
    files: Option<PictureFiles>,
    notices: notifications::Notices,
    sound: Sound,
    task: Option<iced::task::Handle>,
    sequence: u64,
}

impl Media {
    pub fn reshape_avatars(&mut self, percent: u8) {
        self.avatars.reshape(percent);
    }

    pub fn recording(&self) -> bool {
        matches!(self.sound, Sound::Recording { .. })
    }
    /// 连接变化后重建会话相关状态，已加载的图片继续使用。
    fn reconnect(&mut self) {
        self.pictures.restart();
        *self = Self {
            pictures: std::mem::take(&mut self.pictures),
            files: self.files.take(),
            ..Self::default()
        };
    }
    pub fn sending(&self) -> bool {
        matches!(self.sound, Sound::Sending)
    }
    pub fn stop(&mut self) {
        if !matches!(self.sound, Sound::Sending) {
            self.finish();
        }
    }
    fn finish(&mut self) {
        self.sound = Sound::Idle;
        self.task = None;
        self.sequence += 1;
    }
}

#[derive(Clone, Debug)]
pub(super) enum MediaAction {
    Notifications(bool),
    CloseToTray(bool),
    Preview(bool),
    /// 选择头像图片，参数是群聊编号，没有时为自己的头像。
    Choose(Option<i64>),
    Uploaded(u64, Avatar, Result<Option<i64>, String>),
    Fetched(u64, Avatar, i64, Option<(i64, Option<::image::RgbaImage>)>),
    Loaded(u64, i64, Result<Handle, Status>),
    Reload(i64),
    ClearPictures,
    Record,
    Stop,
    Submit,
    Play(i64),
    Done(u64, u64, Result<Option<Value>, String>),
}

impl App {
    pub(super) fn media_event(&mut self, event: &Event) -> Task<Action> {
        static SESSION: AtomicU64 = AtomicU64::new(1);
        if let Some(files) = &self.media.files {
            files.observe(event);
        }
        match event {
            Event::Online(_) => {
                self.media.reconnect();
                if let Some(client) = self.client.as_ref() {
                    self.media
                        .files
                        .get_or_insert_with(|| PictureFiles::new(client.directory()));
                    match client.transfer() {
                        Ok(transfer) => {
                            self.media.session = Some(Session {
                                id: SESSION.fetch_add(1, Ordering::Relaxed),
                                transfer: Arc::new(transfer),
                                downloads: Arc::new(Semaphore::new(4)),
                            })
                        }
                        Err(e) => self.fail(e),
                    }
                }
            }
            Event::Offline => self.media.reconnect(),
            Event::LoggedOut(_) => self.media = Media::default(),
            Event::Notification(kind, p) if kind == "message_updated" && p["deleted"] == true => {
                self.media.pictures.forget(number(&p["id"]));
                if matches!(self.media.sound, Sound::Playing {message, ..} if p["id"]==message) {
                    self.media.stop()
                }
            }
            _ => {}
        }
        let Some(session) = &self.media.session else {
            return Task::none();
        };
        if let Event::Reply {
            method: "clear_avatar",
            params,
            result,
        } = event
        {
            let key = params["conversation"]
                .as_i64()
                .map_or(Avatar::User(self.user), Avatar::Group);
            return self.media.avatars.change(
                key,
                number(&result["avatar_revision"]),
                false,
                session,
            );
        }
        let avatars = self
            .media
            .avatars
            .events(event, &self.data.conversations, session);
        Task::batch([avatars, self.notices(event)])
    }

    pub(super) fn media_update(&mut self, action: MediaAction) -> Task<Action> {
        use MediaAction::*;
        if let CloseToTray(enabled) = action {
            if self.desktop.set_close_to_tray(enabled).is_err() {
                self.fail("无法保存窗口设置");
            }
            return Task::none();
        }
        if let ClearPictures = action {
            if let Some(files) = &self.media.files {
                self.fail(match files.clear() {
                    Ok(()) => "已清除图片缓存",
                    Err(_) => "无法清除图片缓存",
                });
            }
            return Task::none();
        }
        if matches!(action, Notifications(_) | Preview(_)) {
            return self.toggle_notice(action);
        }
        let Some(session) = &self.media.session else {
            return Task::none();
        };
        let id = session.id;
        match action {
            Choose(group) if !self.media.avatars.editing => {
                self.media.avatars.editing = true;
                let key = group.map_or(Avatar::User(self.user), Avatar::Group);
                return Task::perform(avatar::edit(session.transfer.clone(), key), move |r| {
                    Action::Media(Uploaded(id, key, r))
                });
            }
            Uploaded(s, key, result) if s == id => {
                self.media.avatars.editing = false;
                match result {
                    Ok(Some(revision)) => {
                        return self.media.avatars.change(key, revision, true, session);
                    }
                    Ok(None) => {}
                    Err(e) => self.fail(e),
                }
            }
            Fetched(s, key, revision, picture) if s == id => {
                self.media.avatars.received(key, revision, picture)
            }
            Loaded(s, message, image) if s == id => {
                self.media.pictures.finish(message, image);
                return self.load_pictures();
            }
            Reload(message) => {
                self.media.pictures.forget(message);
                return self.load_pictures();
            }
            Play(mid) if matches!(self.media.sound,Sound::Playing {message, ..} if message==mid) => {
                if let Sound::Playing { pause, .. } = &self.media.sound {
                    pause.send_modify(|value| *value = !*value);
                }
            }
            Record | Play(_) if matches!(self.media.sound, Sound::Idle | Sound::Playing { .. }) => {
                let transfer = session.transfer.clone();
                self.media.stop();
                let seq = self.media.sequence;
                let room = self.timeline.id;
                let task = if let Play(mid) = action {
                    let (pause, receiver) = watch::channel(false);
                    self.media.sound = Sound::Playing {
                        message: mid,
                        pause,
                    };
                    Task::perform(voice::play(transfer, room, mid, receiver), move |r| {
                        Action::Media(Done(id, seq, r.map(|_| None)))
                    })
                } else {
                    let (end, stop) = oneshot::channel();
                    self.media.sound = Sound::Recording {
                        since: Instant::now(),
                        end,
                    };
                    let reply = self.drafts.get(&room).map_or(0, |d| d.reply_to);
                    Task::perform(voice::record(transfer, room, reply, stop), move |r| {
                        Action::Media(Done(id, seq, r.map(Some)))
                    })
                };
                let (task, handle) = task.abortable();
                self.media.task = Some(handle.abort_on_drop());
                return task;
            }
            Submit if self.media.recording() => {
                if let Sound::Recording { end, .. } =
                    std::mem::replace(&mut self.media.sound, Sound::Sending)
                {
                    let _ = end.send(());
                }
            }
            Stop => self.media.stop(),
            Done(s, seq, result) if s == id && seq == self.media.sequence => {
                self.media.finish();
                match result {
                    Ok(Some(message)) => {
                        if message["conversation"] == self.timeline.id
                            && let Some(reply) = message["reply"]["id"].as_i64()
                            && self
                                .drafts
                                .get(&self.timeline.id)
                                .is_some_and(|draft| draft.reply_to == reply)
                        {
                            self.change_draft(Action::Reply(0));
                        }
                        return self.incoming(message);
                    }
                    Ok(None) => {}
                    Err(e) => self.fail(e),
                }
            }
            _ => {}
        }
        Task::none()
    }

    /// 弹窗直接收到的用户列表不经过事件，需要在这里读取头像。
    pub(super) fn observe_avatars(&mut self, users: &[Value]) -> Task<Action> {
        match &self.media.session {
            Some(session) => self.media.avatars.list(users, session),
            None => Task::none(),
        }
    }

    pub(super) fn media_tools(&self) -> Ui<'_> {
        match &self.media.sound {
            Sound::Recording { since, .. } => row![
                view::btn(
                    format!("发送 {}″", since.elapsed().as_secs().min(600)),
                    Action::Media(MediaAction::Submit)
                ),
                view::link("取消", Action::Media(MediaAction::Stop))
            ]
            .into(),
            Sound::Sending => view::hint("语音发送中…"),
            _ if self.media.session.is_none()
                || self
                    .drafts
                    .get(&self.timeline.id)
                    .is_some_and(|d| !d.text.is_empty())
                || !self.can_type() =>
            {
                iced::widget::space::horizontal().width(0).into()
            }
            _ => Icon::Mic.button(
                "录语音",
                Action::Media(MediaAction::Record),
                &self.skin().metrics,
            ),
        }
    }

    pub(super) fn voice(&self, m: &Value) -> Ui<'_> {
        let id = number(&m["id"]);
        let voice = &m["attachment"]["voice"];
        let seconds = (number(&voice["duration_ms"]) / 1000).max(1);
        let label = match &self.media.sound {
            Sound::Playing { message, pause } if *message == id => {
                if *pause.borrow() {
                    "继续"
                } else {
                    "暂停"
                }
            }
            _ => "播放",
        };
        let shape = string(&voice["waveform"])
            .as_bytes()
            .chunks_exact(2)
            .step_by(3)
            .take(22)
            .filter_map(|pair| {
                let value = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
                Some(['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][usize::from(value / 32)])
            })
            .collect::<String>();
        view::link(
            format!("{label}  {shape}  {seconds}″"),
            Action::Media(MediaAction::Play(id)),
        )
    }
}

#[cfg(test)]
mod tests;
