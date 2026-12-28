use serde::Deserialize;
use serde_json::{Value, json};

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

/// 目录按编号倒序。普通分页总是传 query，省略它表示只核对指定编号的记录。
pub struct ChannelLookup(pub i64);

impl ChannelLookup {
    pub fn params(&self) -> Value {
        self.0
            .checked_add(1)
            .map_or_else(|| json!({}), |before| json!({"before":before}))
    }

    pub fn from_params(params: &Value) -> Option<Self> {
        if params.get("query").is_some() {
            return None;
        }
        let id = match params.get("before") {
            Some(before) => before.as_i64()?.checked_sub(1)?,
            None => i64::MAX,
        };
        Some(Self(id))
    }

    pub fn apply<T: From<Channel>>(
        self,
        page: ChannelPage,
        rows: &mut Vec<T>,
        id: impl Fn(&T) -> i64,
    ) {
        let Some(index) = rows.iter().position(|row| id(row) == self.0) else {
            return;
        };
        if let Some(row) = page
            .channels
            .into_iter()
            .next()
            .filter(|c| c.conversation == self.0)
        {
            rows[index] = row.into();
        } else {
            rows.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_channel_lookup_is_distinct_from_browsing() {
        for id in [1, i64::MAX] {
            let params = ChannelLookup(id).params();
            assert_eq!(ChannelLookup::from_params(&params).unwrap().0, id);
        }
        assert!(ChannelLookup::from_params(&json!({"query":"", "before":7})).is_none());
    }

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
