use crate::App;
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
    pub size: u64,
    pub picture: Option<Handle>,
    /// 语音的时长（毫秒）和波形。
    pub voice: Option<(i64, Vec<u8>)>,
    pub reply_to: i64,
    pub phase: Phase,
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
    pub(crate) fn download_phase(&self, _message: i64, _item: Option<i64>) -> Phase {
        Phase::default()
    }

    pub(crate) fn outgoing(&self, _room: i64) -> Vec<Outgoing> {
        Vec::new()
    }

    pub(crate) fn playback(&self, _message: i64) -> Playback {
        Playback::default()
    }
}
