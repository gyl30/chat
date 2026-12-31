use super::{FileAction, UploadAction};
use crate::{Action, App, kit::Entry};
use chat_client::DownloadSource;
use chat_ui_media::{downloads::Status, size_text};
use iced::widget::image::Handle;

/// 一个附件的传输进度，由消息气泡画成圆环和文字。
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    /// 没有正在进行的传输。
    #[default]
    Idle,
    Checking,
    Running {
        done: u64,
        total: u64,
    },
    Paused {
        done: u64,
        total: u64,
    },
    Done,
    Failed(String),
}

/// 还没有发送成功的附件，在消息列表末尾按创建时间显示。
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub id: i64,
    pub created: i64,
    pub name: String,
    pub caption: String,
    pub size: u64,
    pub picture: Option<Handle>,
    /// 语音的时长（毫秒）和波形。
    pub voice: Option<(i64, Vec<u8>)>,
    pub reply_to: i64,
    pub phase: Phase,
    /// 暂停的原因，显示在状态文字下方。
    pub note: Option<String>,
}

impl Outgoing {
    /// 文件名下方的状态文字。
    pub fn detail(&self) -> String {
        let size = size_text(self.size, 1);
        match self.phase {
            Phase::Running { done, total } => {
                format!("{} / {}", size_text(done, 1), size_text(total, 1))
            }
            Phase::Paused { done, total } if done > 0 => {
                format!("已暂停 · {} / {}", size_text(done, 1), size_text(total, 1))
            }
            Phase::Paused { .. } => format!("已暂停 · {size}"),
            _ => format!("正在校验文件… · {size}"),
        }
    }
}

/// 语音消息的播放状态，`position` 的单位是毫秒。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Playback {
    pub loading: bool,
    pub playing: bool,
    pub position: i64,
}

impl App {
    /// 已收到消息中附件的下载状态。`item` 是合并记录中的序号。
    /// 点按附件时发送 `FileAction::Activate(message, item)`。
    pub(crate) fn download_phase(&self, message: i64, item: Option<i64>) -> Phase {
        let source = DownloadSource {
            conversation: self.timeline.id,
            message,
            item,
        };
        let Some(task) = self.files.downloads.primary(source) else {
            return Phase::Idle;
        };
        match task.status() {
            Status::Running(None) => Phase::Checking,
            Status::Running(Some((done, total))) => Phase::Running { done, total },
            Status::Complete if task.path.is_file() => Phase::Done,
            Status::Failed(reason) => Phase::Failed(reason),
            _ => Phase::Idle,
        }
    }

    pub(crate) fn outgoing(&self, room: i64) -> Vec<Outgoing> {
        let mut rows = self.files.uploads.outgoing(room);
        if room == self.timeline.id {
            rows.retain(|row| {
                !self
                    .timeline
                    .messages
                    .iter()
                    .any(|m| m["client_id"] == row.id && m["from"] == self.user)
            });
        }
        rows
    }

    /// 点按发送中附件的圆环时执行的动作。
    pub(crate) fn outgoing_action(&self, row: &Outgoing) -> Option<Action> {
        let action = match row.phase {
            Phase::Running { .. } => UploadAction::Pause(row.id),
            Phase::Paused { .. } => {
                let room = self.files.uploads.room(row.id)?;
                if !self.can_post_to(room) {
                    return None;
                }
                UploadAction::Resume(row.id)
            }
            _ => UploadAction::Cancel(row.id),
        };
        Some(Action::Files(FileAction::Upload(action)))
    }

    /// 发送中附件的右键菜单。
    pub(crate) fn outgoing_menu(&self, row: &Outgoing) -> Vec<Entry> {
        let action = |action| Action::Files(FileAction::Upload(action));
        let transfer = match row.phase {
            Phase::Paused { .. } => Entry::plain("继续上传", action(UploadAction::Resume(row.id)))
                .enabled(self.outgoing_action(row).is_some()),
            _ => Entry::plain("暂停上传", action(UploadAction::Pause(row.id))),
        };
        let name = Action::Chat(crate::chat::ChatAction::Copy(row.name.clone()));
        vec![
            Entry::plain("复制", name),
            transfer,
            Entry::plain("取消上传", action(UploadAction::Cancel(row.id))).enabled(self.connected),
        ]
    }

    /// 语音消息的播放状态，点按时发送 `MediaAction::Play(message)`。
    pub(crate) fn playback(&self, message: i64) -> Playback {
        self.media.playback(message)
    }
}
