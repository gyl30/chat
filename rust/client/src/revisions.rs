use serde_json::Value;
use std::collections::{HashMap, VecDeque};

/// 正文按编辑时间排序，撤回是终态。表情、投票和引用各有独立的版本。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum MessageRevision {
    #[default]
    Original,
    Edited(i64),
    Deleted,
}

impl MessageRevision {
    pub fn of(row: &Value) -> Self {
        if row["deleted"] == true {
            Self::Deleted
        } else if let Some(time) = row["edited_at"].as_i64().filter(|&t| t > 0) {
            Self::Edited(time)
        } else {
            Self::Original
        }
    }
}

/// 保留当前会话在历史请求期间收到的更新，直到所有可能返回旧快照的请求结束。
#[derive(Debug, Default)]
pub struct PageChanges {
    pending: VecDeque<i64>,
    changes: HashMap<i64, Value>,
    polls: HashMap<i64, Value>,
    reactions: HashMap<i64, Value>,
}

impl PageChanges {
    pub fn begin(&mut self, conversation: i64) {
        self.pending.push_back(conversation);
    }

    /// 返回失败请求所属的会话。
    pub fn finish_failed(&mut self) -> Option<i64> {
        let room = self.pending.front().copied()?;
        self.finish_reply(room);
        Some(room)
    }

    pub fn finish_reply(&mut self, conversation: i64) {
        let Some(index) = self.pending.iter().position(|&id| id == conversation) else {
            return;
        };
        self.pending.remove(index);
        if self.pending.is_empty() {
            self.clear();
        }
    }

    /// 切换会话只丢弃更新，先前的请求仍会返回。
    pub fn clear(&mut self) {
        self.changes.clear();
        self.polls.clear();
        self.reactions.clear();
    }

    /// 投票摘要按自己的版本合并，不能把它当成完整消息覆盖正文或撤回状态。
    pub fn record_poll(&mut self, id: i64, summary: &Value) {
        if !self.pending.is_empty()
            && id > 0
            && let Some(revision) = summary["revision"].as_i64().filter(|&r| r > 0)
            && self
                .poll(id)
                .is_none_or(|old| old["revision"].as_i64() < Some(revision))
        {
            self.polls.insert(id, summary.clone());
        }
    }

    pub fn poll(&self, id: i64) -> Option<&Value> {
        self.polls.get(&id)
    }

    /// 表情回应的通知不含正文，与投票一样单独保留。
    pub fn record_reactions(&mut self, id: i64, update: &Value) {
        let revision = |v: &Value| v["reaction_revision"].as_i64();
        if !self.pending.is_empty()
            && id > 0
            && revision(update) > self.reactions(id).and_then(revision)
        {
            self.reactions.insert(id, update.clone());
        }
    }

    pub fn reactions(&self, id: i64) -> Option<&Value> {
        self.reactions.get(&id)
    }

    pub fn record(&mut self, row: &Value) {
        if !self.pending.is_empty()
            && let Some(id) = row["id"].as_i64().filter(|&id| id > 0)
            && MessageRevision::of(row) > self.get(id).map(MessageRevision::of).unwrap_or_default()
        {
            self.changes.insert(id, row.clone());
        }
    }

    pub fn get(&self, id: i64) -> Option<&Value> {
        self.changes.get(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pending_polls_keep_the_newest_summary_until_all_pages_finish() {
        let mut pages = PageChanges::default();
        let summary = json!({"revision":5,"closed":true});
        pages.record_poll(7, &summary);
        assert!(pages.poll(7).is_none());
        pages.begin(3);
        pages.begin(3);
        pages.record_poll(7, &summary);
        pages.record_poll(7, &json!({"revision":4}));
        pages.record(&json!({"id":7,"deleted":true}));
        pages.finish_failed();
        assert_eq!(pages.poll(7), Some(&summary));
        assert_eq!(pages.get(7).unwrap()["deleted"], true);
        pages.finish_reply(3);
        assert!(pages.poll(7).is_none());
        pages.begin(3);
        pages.record_poll(7, &summary);
        pages.clear();
        assert!(pages.poll(7).is_none());
    }

    #[test]
    fn previous_room_reply_does_not_end_the_current_page() {
        let mut pages = PageChanges::default();
        pages.begin(7);
        pages.record(&json!({"id":1,"deleted":true}));
        pages.clear();
        pages.begin(8);
        let update = json!({"id":2,"edited_at":10,"text":"修改"});
        pages.record(&update);
        pages.finish_failed();
        pages.finish_reply(7);
        assert_eq!(pages.get(1), None);
        assert_eq!(pages.get(2), Some(&update));
        pages.finish_reply(8);
        assert_eq!(pages.get(2), None);
    }

    #[test]
    fn overlapping_pages_keep_the_latest_edit_and_retraction_until_both_finish() {
        let mut changes = PageChanges::default();
        let old = json!({"id":7,"edited_at":1,"text":"旧稿"});
        let new = json!({"id":7,"edited_at":2,"text":"新稿"});
        let deleted = json!({"id":7,"deleted":true,"edited_at":2,"text":""});
        changes.record(&old);
        changes.begin(7);
        assert_eq!(changes.get(7), None);
        changes.record(&new);
        changes.begin(7);
        changes.record(&old);
        changes.finish_reply(7);
        assert_eq!(changes.get(7), Some(&new));
        changes.record(&deleted);
        changes.record(&new);
        assert_eq!(changes.get(7), Some(&deleted));
        changes.finish_reply(7);
        assert_eq!(changes.get(7), None);
    }
}
