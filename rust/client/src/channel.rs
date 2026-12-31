use serde::Deserialize;
use serde_json::Value;

/// 只有已知、可发布的会话才可用作发送或转发目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Direct,
    Group,
    ChannelOwner,
    Subscriber,
    Unknown,
}

impl Access {
    pub fn of(conversation: &Value) -> Self {
        match conversation["kind"].as_str() {
            Some("direct") => Self::Direct,
            Some("group") => Self::Group,
            Some("channel") if conversation["speech_role"] == 2 => Self::ChannelOwner,
            Some("channel") => Self::Subscriber,
            _ => Self::Unknown,
        }
    }

    pub fn channel(self) -> bool {
        matches!(self, Self::ChannelOwner | Self::Subscriber)
    }

    pub fn writable(self) -> bool {
        matches!(self, Self::Direct | Self::Group | Self::ChannelOwner)
    }

    pub fn has_members(self) -> bool {
        matches!(self, Self::Direct | Self::Group)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Channel {
    pub conversation: i64,
    pub title: String,
    pub owner: i64,
    pub subscriber_count: u64,
    pub subscribed: bool,
    #[serde(default)]
    pub owner_username: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct ChannelPage {
    pub channels: Vec<Channel>,
    pub next: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_channel_owner_can_publish() {
        for role in [0, 1, 3] {
            let access = Access::of(&json!({"kind":"channel","speech_role":role}));
            assert!(access.channel() && !access.writable() && !access.has_members());
        }
        let owner = Access::of(&json!({"kind":"channel","speech_role":2}));
        assert!(owner.channel() && owner.writable() && !owner.has_members());
        for kind in ["direct", "group"] {
            assert!(Access::of(&json!({"kind":kind})).writable());
        }
        assert!(!Access::of(&Value::Null).writable());
    }
}
