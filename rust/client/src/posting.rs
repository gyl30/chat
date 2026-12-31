use crate::channel::Access;
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Posting {
    /// 会话不存在或没有加入。
    #[default]
    Unavailable,
    Subscriber,
    Blocked,
    GroupMuted,
    Banned,
    /// 解除禁言的时刻，以及用于显示的毫秒时间戳。
    MutedUntil(Instant, i64),
    Allowed,
}

impl Posting {
    pub fn writable(self) -> bool {
        match self {
            Self::Allowed => true,
            Self::MutedUntil(end, _) => end <= Instant::now(),
            _ => false,
        }
    }

    pub fn for_room(v: &Value) -> Self {
        let access = Access::of(v);
        if access.channel() && !access.writable() {
            return Self::Subscriber;
        }
        if !access.writable() {
            return Self::Unavailable;
        }
        if access != Access::Group || v["speech_role"].as_i64().unwrap_or(0) > 0 {
            return Self::Allowed;
        }
        if v["group_muted"] == true {
            return Self::GroupMuted;
        }
        let until = v["speech_until"].as_i64().unwrap_or(0);
        if until == -1 {
            return Self::Banned;
        }
        let now = std::time::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis() as i64;
        let remaining = until.saturating_sub(now);
        if remaining <= 0 {
            return Self::Allowed;
        }
        Instant::now()
            .checked_add(Duration::from_millis(remaining as u64))
            .map_or(Self::Banned, |end| Self::MutedUntil(end, until))
    }
}
