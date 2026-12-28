use crate::channel::Access;
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Posting {
    #[default]
    ReadOnly,
    Allowed,
    Blocked,
    MutedUntil(Instant),
}

impl Posting {
    pub fn writable(self) -> bool {
        match self {
            Self::Allowed => true,
            Self::Blocked | Self::ReadOnly => false,
            Self::MutedUntil(end) => end <= Instant::now(),
        }
    }

    pub fn for_room(v: &Value, received: Instant) -> Self {
        let access = Access::of(v);
        if !access.writable() {
            return Self::ReadOnly;
        }
        if access != Access::Group || v["speech_role"].as_i64().unwrap_or(0) > 0 {
            return Self::Allowed;
        }
        let until = v["speech_until"].as_i64().unwrap_or(0);
        if v["group_muted"] == true || until == -1 {
            return Self::ReadOnly;
        }
        let (now, received) = match v["server_time"].as_i64() {
            Some(server) => (server, received),
            None => (
                std::time::UNIX_EPOCH
                    .elapsed()
                    .unwrap_or_default()
                    .as_millis() as i64,
                Instant::now(),
            ),
        };
        let remaining = until.saturating_sub(now);
        if remaining <= 0 {
            return Self::Allowed;
        }
        received
            .checked_add(Duration::from_millis(remaining as u64))
            .map_or(Self::ReadOnly, Self::MutedUntil)
    }
}
