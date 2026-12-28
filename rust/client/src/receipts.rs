use crate::channel::Access;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Receipt {
    Sent,
    Read,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Readers {
    Direct(i64),
    Group,
    #[default]
    None,
}

impl Readers {
    pub fn of(room: &Value) -> Self {
        match Access::of(room) {
            Access::Direct => room["user"]
                .as_i64()
                .filter(|&id| id > 0)
                .map_or(Self::None, Self::Direct),
            Access::Group => Self::Group,
            _ => Self::None,
        }
    }
}

/// 单个会话中其他用户的已读位置。自己的阅读进度由窗口单独上报。
#[derive(Default)]
pub struct Receipts {
    readers: Readers,
    positions: HashMap<i64, i64>,
    joined: HashMap<i64, i64>,
    read: ReadRanges,
}

/// 非空、互不相邻的已读区间 (入群时的消息编号, 已读位置]。
#[derive(Default)]
struct ReadRanges(BTreeMap<i64, i64>);

impl ReadRanges {
    fn include(&mut self, mut start: i64, mut end: i64) {
        if start >= end {
            return;
        }
        if let Some((&left, &right)) = self.0.range(..=start).next_back()
            && right >= start
        {
            if right >= end {
                return;
            }
            start = left;
        }
        while let Some((&next, &last)) = self.0.range(start..=end).next() {
            end = end.max(last);
            self.0.remove(&next);
        }
        self.0.insert(start, end);
    }

    fn contains(&self, id: i64) -> bool {
        self.0
            .range(..id)
            .next_back()
            .is_some_and(|(_, &last)| last >= id)
    }
}

impl Receipts {
    pub fn readers(&self) -> Readers {
        self.readers
    }

    pub fn set_readers(&mut self, readers: Readers) {
        self.readers = readers;
    }

    pub fn replace_members(&mut self, members: &[Value]) {
        self.joined.clear();
        for member in members {
            if let (Some(id), Some(after)) =
                (member["id"].as_i64(), member["joined_message_id"].as_i64())
                && id > 0
                && after >= 0
            {
                self.joined.insert(id, after);
            }
        }
        self.read = ReadRanges::default();
        for (user, &after) in &self.joined {
            if let Some(&position) = self.positions.get(user) {
                self.read.include(after, position);
            }
        }
    }

    pub fn merge_history(&mut self, page: &Value, me: i64) {
        for row in page["read_positions"].as_array().into_iter().flatten() {
            self.observe(row, me);
        }
    }

    /// 返回本次新增的已读区间。成员列表可能晚于已读通知到达。
    pub fn observe(&mut self, row: &Value, me: i64) -> Option<RangeInclusive<i64>> {
        let user = row["user"].as_i64().filter(|&u| u > 0 && u != me)?;
        let message = row["message"].as_i64().filter(|&m| m > 0)?;
        let last = self.positions.entry(user).or_default();
        if *last >= message {
            return None;
        }
        let previous = std::mem::replace(last, message);
        let joined = self.joined.get(&user).copied();
        if let Some(after) = joined {
            self.read.include(after, message);
        }
        let after = match self.readers {
            Readers::Direct(peer) if peer == user => previous,
            Readers::Group => previous.max(joined?),
            _ => return None,
        };
        (after < message).then(|| after + 1..=message)
    }

    fn reached(&self, user: i64, message: i64) -> bool {
        self.positions
            .get(&user)
            .is_some_and(|&last| last >= message)
    }

    /// 已读详情只包含当前群成员，且只计算其入群后可见的消息。
    pub fn member_read(&self, user: i64, message: i64) -> bool {
        self.readers == Readers::Group
            && self.joined.get(&user).is_some_and(|&after| after < message)
            && self.reached(user, message)
    }

    pub fn status(&self, id: i64, mine: bool, deleted: bool) -> Option<Receipt> {
        if !mine || deleted || id <= 0 {
            return None;
        }
        let read = match self.readers {
            Readers::Direct(peer) => self.reached(peer, id),
            Readers::Group => self.read.contains(id),
            Readers::None => false,
        };
        Some(if read { Receipt::Read } else { Receipt::Sent })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_peer_can_advance_direct_receipts() {
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::of(&json!({"kind":"direct","user":2})));
        receipts.merge_history(
            &json!({"read_positions":[
                {"user":1,"message":100},{"user":3,"message":100},{"user":2,"message":5}
            ]}),
            1,
        );
        assert_eq!(receipts.status(5, true, false), Some(Receipt::Read));
        assert_eq!(receipts.status(6, true, false), Some(Receipt::Sent));
        assert_eq!(
            receipts.observe(&json!({"user":2,"message":9}), 1),
            Some(6..=9)
        );
        receipts.merge_history(&json!({"read_positions":[{"user":2,"message":4}]}), 1);
        assert_eq!(receipts.status(9, true, false), Some(Receipt::Read));
        assert_eq!(receipts.status(9, false, false), None);
        assert_eq!(receipts.status(9, true, true), None);
        assert_eq!(receipts.status(0, true, false), None);
    }

    #[test]
    fn each_group_reader_has_their_own_join_boundary() {
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::Group);
        receipts.merge_history(
            &json!({"read_positions":[
                {"user":1,"message":30},{"user":2,"message":20},{"user":3,"message":9}
            ]}),
            1,
        );
        assert_eq!(receipts.status(20, true, false), Some(Receipt::Sent));
        let members = [
            json!({"id":1,"joined_message_id":0}),
            json!({"id":2,"joined_message_id":10}),
            json!({"id":3,"joined_message_id":0}),
        ];
        receipts.replace_members(&members);
        let status = |id| receipts.status(id, true, false).unwrap();
        assert_eq!(
            [9, 10, 11, 20, 21].map(status),
            [
                Receipt::Read,
                Receipt::Sent,
                Receipt::Read,
                Receipt::Read,
                Receipt::Sent
            ]
        );
        receipts.replace_members(&members[..2]);
        assert_eq!(receipts.status(9, true, false), Some(Receipt::Sent));
        receipts.replace_members(&[json!({"id":3,"joined_message_id":20})]);
        assert_eq!(
            receipts.observe(&json!({"user":3,"message":25}), 1),
            Some(21..=25)
        );
        assert_eq!(receipts.status(20, true, false), Some(Receipt::Sent));
    }

    #[test]
    fn member_details_respect_join_order_and_monotonic_read_positions() {
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::Group);
        receipts.merge_history(
            &json!({"read_positions":[
                {"user":1,"message":40},{"user":2,"message":20},{"user":2,"message":15}
            ]}),
            1,
        );
        assert!(!receipts.member_read(2, 20));
        receipts.replace_members(&[
            json!({"id":1,"joined_message_id":0}),
            json!({"id":2,"joined_message_id":10}),
        ]);
        assert!(!receipts.member_read(1, 20));
        assert!(!receipts.member_read(2, 10));
        assert!(receipts.member_read(2, 11));
        assert!(receipts.member_read(2, 20));
        assert!(!receipts.member_read(2, 21));
        receipts.set_readers(Readers::Direct(2));
        assert!(!receipts.member_read(2, 20));
        receipts.set_readers(Readers::Group);
        receipts.replace_members(&[]);
        assert!(!receipts.member_read(2, 20));
        receipts.replace_members(&[json!({"id":2,"joined_message_id":20})]);
        assert!(!receipts.member_read(2, 20));
    }

    #[test]
    fn channels_never_reveal_subscriber_reads() {
        let mut receipts = Receipts::default();
        receipts.set_readers(Readers::of(&json!({"kind":"channel","speech_role":2})));
        receipts.replace_members(&[json!({"id":2,"joined_message_id":0})]);
        assert_eq!(receipts.observe(&json!({"user":2,"message":10}), 1), None);
        assert!(!receipts.member_read(2, 10));
        assert_eq!(receipts.status(10, true, false), Some(Receipt::Sent));
    }
}
