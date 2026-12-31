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
use iced::widget::image::Handle;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{Semaphore, oneshot};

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
    /// 录音已经结束，正在编码。
    Encoding,
    Loading(i64),
    Playing(i64, voice::Player),
}

/// 已下载的语音，超过上限时先丢弃最早的。
#[derive(Default)]
struct VoiceCache(std::collections::VecDeque<(i64, Arc<[u8]>)>);

impl VoiceCache {
    const LIMIT: usize = 32 * 1024 * 1024;

    fn get(&self, message: i64) -> Option<Arc<[u8]>> {
        let (_, audio) = self.0.iter().find(|(id, _)| *id == message)?;
        Some(audio.clone())
    }

    fn insert(&mut self, message: i64, audio: Arc<[u8]>) {
        self.0.push_back((message, audio));
        while self.0.iter().map(|(_, audio)| audio.len()).sum::<usize>() > Self::LIMIT {
            self.0.pop_front();
        }
    }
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
    voices: VoiceCache,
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

    /// 正在编码的录音不受影响。
    pub fn stop(&mut self) {
        if !matches!(self.sound, Sound::Encoding) {
            self.finish();
        }
    }

    pub fn playing(&self) -> bool {
        matches!(&self.sound, Sound::Playing(_, player) if player.playing())
    }

    /// 录音的时长，毫秒。
    pub fn recorded(&self) -> i64 {
        match &self.sound {
            Sound::Recording { since, .. } => {
                (since.elapsed().as_millis() as i64).min(voice::MAX_DURATION)
            }
            _ => 0,
        }
    }

    pub fn thumbnail(&self, message: i64) -> Option<&Handle> {
        self.pictures.get(message)
    }

    pub fn playback(&self, message: i64) -> crate::files::state::Playback {
        match &self.sound {
            Sound::Loading(id) if *id == message => crate::files::state::Playback {
                loading: true,
                ..Default::default()
            },
            Sound::Playing(id, player) if *id == message => crate::files::state::Playback {
                loading: false,
                playing: player.playing(),
                position: player.position(),
            },
            _ => Default::default(),
        }
    }

    fn voice_of(&self) -> i64 {
        match self.sound {
            Sound::Loading(id) | Sound::Playing(id, _) => id,
            _ => 0,
        }
    }

    /// 连接变化后重建会话相关状态，已加载的图片继续使用。
    fn reconnect(&mut self) {
        self.pictures.restart();
        *self = Self {
            pictures: std::mem::take(&mut self.pictures),
            files: self.files.take(),
            voices: std::mem::take(&mut self.voices),
            ..Self::default()
        };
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
    /// 播放、暂停或继续一条语音。
    Play(i64),
    /// 播放期间定时刷新进度。
    Progress,
    Recorded(u64, Result<voice::Recording, String>),
    Staged(u64, Result<chat_client::Upload, String>),
    Voice(u64, i64, Result<Arc<[u8]>, String>),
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
                if p["id"] == self.media.voice_of() {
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
            Play(message) if message == self.media.voice_of() => {
                if let Sound::Playing(_, player) = &self.media.sound {
                    player.toggle();
                }
            }
            Play(message) if !matches!(self.media.sound, Sound::Encoding) => {
                let transfer = session.transfer.clone();
                self.media.stop();
                if let Some(audio) = self.media.voices.get(message) {
                    self.start_playing(message, audio);
                    return Task::none();
                }
                self.media.sound = Sound::Loading(message);
                let turn = self.media.sequence;
                let room = self.timeline.id;
                return self.sound_task(voice::fetch(transfer, room, message), move |result| {
                    Voice(turn, message, result.map(Arc::from))
                });
            }
            Voice(turn, message, result) if turn == self.media.sequence => match result {
                Ok(audio) => {
                    self.media.voices.insert(message, audio.clone());
                    self.start_playing(message, audio);
                }
                Err(reason) => {
                    self.media.finish();
                    self.fail(format!("语音加载失败：{reason}"));
                }
            },
            Progress => {
                if matches!(&self.media.sound, Sound::Playing(_, player) if player.finished()) {
                    self.media.finish();
                }
            }
            Record if !matches!(self.media.sound, Sound::Recording { .. } | Sound::Encoding) => {
                self.media.stop();
                let (end, stop) = oneshot::channel();
                self.media.sound = Sound::Recording {
                    since: Instant::now(),
                    end,
                };
                let turn = self.media.sequence;
                return self.sound_task(voice::record(stop), move |result| Recorded(turn, result));
            }
            Submit if self.media.recording() => {
                if let Sound::Recording { end, .. } =
                    std::mem::replace(&mut self.media.sound, Sound::Encoding)
                {
                    let _ = end.send(());
                }
            }
            Stop => self.media.stop(),
            Recorded(turn, result) if turn == self.media.sequence => {
                let transfer = session.transfer.clone();
                self.media.finish();
                match result {
                    Ok(recording) => return self.stage_recording(id, transfer, recording),
                    Err(reason) => self.fail(reason),
                }
            }
            Staged(s, result) if s == id => match result {
                Ok(job) => return self.queue_voice(job),
                Err(reason) => self.fail(reason),
            },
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

    fn sound_task<T: Send + 'static>(
        &mut self,
        work: impl Future<Output = T> + Send + 'static,
        then: impl Fn(T) -> MediaAction + Send + 'static,
    ) -> Task<Action> {
        let (task, handle) =
            Task::perform(work, move |result| Action::Media(then(result))).abortable();
        self.media.task = Some(handle.abort_on_drop());
        task
    }

    fn start_playing(&mut self, message: i64, audio: Arc<[u8]>) {
        match voice::Player::open(audio) {
            Ok(player) => self.media.sound = Sound::Playing(message, player),
            Err(reason) => {
                self.media.finish();
                self.fail(reason);
            }
        }
    }

    fn stage_recording(
        &mut self,
        session: u64,
        transfer: Arc<Transfer>,
        recording: voice::Recording,
    ) -> Task<Action> {
        const LIMIT: u64 = 8 * 1024 * 1024;
        let room = self.timeline.id;
        if !self.can_post_to(room) {
            self.timeline.status = match self.posting_reason(room) {
                Some(reason) => format!("{reason}，暂时无法发送语音"),
                None => "当前会话暂时无法发送语音".into(),
            };
            return Task::none();
        }
        if std::fs::metadata(&recording.path).is_ok_and(|meta| meta.len() > LIMIT) {
            self.fail("语音文件超过 8 MiB，无法发送");
            return Task::none();
        }
        let reply = self.drafts.get(&room).map_or(0, |draft| draft.reply_to);
        Task::perform(
            async move {
                transfer
                    .stage_voice(
                        room,
                        reply,
                        &recording.path,
                        recording.duration,
                        recording.waveform.clone(),
                    )
                    .await
            },
            move |result| Action::Media(MediaAction::Staged(session, result)),
        )
    }

    pub(super) fn voice(&self, m: &Value) -> Ui<'_> {
        let id = number(&m["id"]);
        let voice = &m["attachment"]["voice"];
        let seconds = (number(&voice["duration_ms"]) / 1000).max(1);
        let label = match self.playback(id) {
            playback if playback.playing => "暂停",
            playback if playback.loading => "加载中",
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
