use super::*;
use chat_client::MessageRevision;
use std::collections::HashMap;

#[derive(Clone, Copy, Default)]
struct Position {
    message: i64,
    offset: i32,
}

#[derive(Clone, Copy)]
enum Destination {
    Unread,
    Latest,
    Restore(Position),
    Locate(i64),
    Page,
}

/// 停在末尾时，消息多于 `KEEP_MAX` 就只留最近的 `KEEP` 条。
/// 两者留有间隔，避免每条新消息都改动列表开头、使界面重建整页。
const KEEP: usize = 200;
const KEEP_MAX: usize = 300;

struct Snapshot {
    messages: Vec<Message>,
    more_history: bool,
    more_newer: bool,
}

#[derive(Default)]
pub(super) struct Reading {
    top: Position,
    last_visible_top: Option<i64>,
    saved: HashMap<i64, Position>,
    recent: chat_client::Recent<Snapshot>,
    back: Vec<Position>,
    pending: Option<Destination>,
    superseded: usize,
    newest: i64,
    pub(super) activity: HashMap<i64, Activity>,
}

impl Reading {
    pub(super) fn record_activity(&mut self, id: i64, activity: &Activity) {
        if self.pending.is_some() {
            self.activity.entry(id).or_default().merge(activity);
        }
    }
    pub(super) fn disconnected(&mut self) {
        self.activity.clear();
        self.pending = None;
        self.superseded = 0;
    }

    pub(super) fn forget(&mut self, id: i64) {
        self.saved.remove(&id);
        self.drop_snapshot(id);
    }

    pub(super) fn drop_snapshot(&mut self, id: i64) {
        self.recent.take(id);
    }

    /// 会话的首页还没有返回，界面上可能是上次离开时的内容。
    pub(super) fn opening(&self) -> bool {
        self.pending
            .is_some_and(|dest| !matches!(dest, Destination::Page))
    }

    fn cancel(&mut self) {
        self.activity.clear();
        self.superseded += usize::from(self.pending.take().is_some());
    }

    fn finish(&mut self) -> Option<Destination> {
        if self.superseded > 0 {
            self.superseded -= 1;
            return None;
        }
        Some(self.pending.take().unwrap_or(Destination::Page))
    }
}

impl Chat {
    pub(super) fn reset_reading(&mut self) {
        self.reading.cancel();
        self.reading.back.clear();
        self.reading.top = Position::default();
        self.reading.last_visible_top = None;
        self.reading.newest = 0;
        self.state.loading = false;
        self.state.more_history = false;
        self.state.more_newer = false;
        self.state.first_unread = 0;
        self.state.can_go_back = false;
        self.state.anchor = 0;
        self.state.anchor_offset = 0;
    }

    /// 首条可见消息的下标，停在末尾时为空。
    pub(super) fn top_visible(&self) -> Option<usize> {
        let anchor = Some(self.state.anchor).filter(|id| *id > 0);
        let id = self.reading.last_visible_top.or(anchor)?;
        self.state.messages.binary_search_by_key(&id, |m| m.id).ok()
    }

    pub(super) fn record_viewport(&mut self, id: i64, top: i64, offset: i32, bottom: bool) {
        if id != self.state.active || id == 0 {
            return;
        }
        let Ok(index) = self.state.messages.binary_search_by_key(&top, |m| m.id) else {
            return;
        };
        let previous = self.reading.last_visible_top.replace(top);
        if bottom && !self.state.more_newer {
            self.reading.top = Position::default();
        } else if let Some(row) = self.state.messages[index..]
            .iter()
            .find(|m| m.revision != MessageRevision::Deleted)
        {
            self.reading.top = Position {
                message: row.id,
                offset: if top == row.id { offset } else { 0 },
            };
        }
        if let Some(previous) = previous {
            if previous > top && index < 4 && self.state.more_history {
                self.page(false);
            } else if previous < top && bottom && self.state.more_newer {
                self.page(true);
            }
        }
    }

    pub(super) fn scroll_to_end(&mut self) {
        self.scroll_to(Position::default());
    }

    fn scroll_to(&mut self, position: Position) {
        self.reading.last_visible_top = None;
        self.reading.top = position;
        self.state.anchor = position.message;
        self.state.anchor_offset = position.offset;
        self.state.anchor_revision = self.state.anchor_revision.wrapping_add(1);
    }

    pub(super) fn open(&mut self, id: i64) -> bool {
        let saved = if id == self.state.active {
            Some(self.reading.top)
        } else {
            self.reading.saved.get(&id).copied()
        };
        self.navigate(
            id,
            saved
                .filter(|p| p.message > 0)
                .map_or(Destination::Unread, Destination::Restore),
        )
    }

    pub(super) fn locate(&mut self, id: i64, message: i64) -> bool {
        message > 0 && self.navigate(id, Destination::Locate(message))
    }

    pub(super) fn go_back(&mut self) -> bool {
        let Some(pos) = self.reading.back.last().copied() else {
            return false;
        };
        let target = if pos.message == 0 {
            Destination::Latest
        } else {
            Destination::Restore(pos)
        };
        if !self.navigate(self.state.active, target) {
            return false;
        }
        self.reading.back.pop();
        self.state.can_go_back = !self.reading.back.is_empty();
        true
    }

    pub(super) fn latest(&mut self) -> bool {
        if self.state.active == 0 {
            return false;
        }
        if (self.state.more_newer || self.reading.pending.is_some())
            && !matches!(self.reading.pending, Some(Destination::Latest))
            && !self.navigate(self.state.active, Destination::Latest)
        {
            return false;
        }
        self.reading.back.clear();
        self.state.can_go_back = false;
        self.state.first_unread = 0;
        if self.reading.pending.is_none() {
            self.scroll_to(Position::default());
        }
        true
    }

    fn navigate(&mut self, id: i64, dest: Destination) -> bool {
        if id <= 0 {
            return false;
        }
        let mut params = json!({"conversation":id});
        match dest {
            Destination::Unread => params["capture_unread"] = true.into(),
            Destination::Locate(message) => params["around"] = message.into(),
            Destination::Restore(pos) => params["around"] = pos.message.into(),
            Destination::Latest => {}
            Destination::Page => unreachable!(),
        }
        if !self.call("get_messages", params) {
            return false;
        }
        let previous = self.state.active;
        if id != previous {
            if self.reading.top.message > 0 {
                self.reading.saved.insert(previous, self.reading.top);
            } else {
                self.reading.saved.remove(&previous);
            }
        } else if matches!(dest, Destination::Locate(_)) {
            self.reading.back.push(self.reading.top);
            self.state.can_go_back = true;
        }
        if id != previous {
            self.keep_snapshot();
        }
        self.set_active(id);
        self.reading.cancel();
        self.reading.pending = Some(dest);
        if id != previous {
            self.show_snapshot(dest);
        }
        self.state.loading = self.state.messages.is_empty();
        true
    }

    fn keep_snapshot(&mut self) {
        let room = self.state.active;
        let mut messages = std::mem::take(&mut self.state.messages);
        let mut more_history = self.state.more_history;
        if messages.len() > KEEP_MAX {
            if self.reading.top.message > 0 {
                return;
            }
            messages.drain(..messages.len() - KEEP);
            more_history = true;
        }
        if room == 0 || messages.is_empty() {
            return;
        }
        let snapshot = Snapshot {
            messages,
            more_history,
            more_newer: self.state.more_newer,
        };
        self.reading.recent.keep(room, snapshot);
    }

    fn show_snapshot(&mut self, dest: Destination) {
        let room = self.state.active;
        let Some(snapshot) = self.reading.recent.take(room) else {
            return;
        };
        let position = match dest {
            Destination::Unread => Position::default(),
            Destination::Restore(pos)
                if snapshot
                    .messages
                    .binary_search_by_key(&pos.message, |m| m.id)
                    .is_ok() =>
            {
                pos
            }
            _ => return,
        };
        self.show_first(snapshot, position);
    }

    /// 首页返回之前先显示的内容。
    fn show_first(&mut self, shown: Snapshot, position: Position) {
        // 离开期间有新消息时，末尾与最新消息之间存在空缺。
        let room = self.state.active;
        let last = shown.messages.last().map_or(0, |m| m.id);
        let behind = self
            .state
            .rooms
            .iter()
            .any(|r| r.id == room && r.last_id > last);
        self.state.messages = shown.messages;
        self.state.more_history = shown.more_history;
        self.state.more_newer = shown.more_newer || behind;
        self.scroll_to(position);
    }

    /// 本地保存的内容先于服务端的回复到达。
    pub(super) fn show_stored(&mut self, room: i64, page: &Value) {
        if room != self.state.active || !self.state.messages.is_empty() {
            return;
        }
        let position = match self.reading.pending {
            Some(Destination::Unread | Destination::Latest) => Position::default(),
            Some(Destination::Restore(position)) => position,
            Some(Destination::Locate(message)) => Position { message, offset: 0 },
            Some(Destination::Page) | None => return,
        };
        let mut messages: Vec<_> = page["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| self.resolve_message(v))
            .collect();
        if messages.is_empty() {
            return;
        }
        let count = messages.len();
        Message::group(&mut messages, 0, count);
        let shown = Snapshot {
            messages,
            more_history: page["has_more"] == true,
            more_newer: page["has_newer"] == true,
        };
        self.show_first(shown, position);
        self.receipts.merge_history(page, self.state.user);
        self.sync_receipts();
        self.state.loading = false;
    }

    /// 长时间停在末尾时丢弃过早的消息，需要时可以重新加载。
    pub(super) fn trim_messages(&mut self) {
        if self.state.messages.len() <= KEEP_MAX
            || self.reading.top.message > 0
            || self.reading.pending.is_some()
            || self.state.more_newer
            || !self.state.selected.is_empty()
            || !self.state.tools.title.is_empty()
        {
            return;
        }
        let excess = self.state.messages.len() - KEEP;
        self.state.messages.drain(..excess);
        self.state.more_history = true;
        if self.state.first_unread < self.state.messages[0].id {
            self.state.first_unread = 0;
        }
        Message::group(&mut self.state.messages, 0, 1);
        self.scroll_to(Position::default());
    }

    pub(super) fn page(&mut self, newer: bool) -> bool {
        if self.reading.pending.is_some() {
            return false;
        }
        let id = self.state.active;
        let params = if newer
            && self.state.more_newer
            && let Some(last) = self.state.messages.last()
        {
            json!({"conversation":id,"after":last.id})
        } else if !newer
            && self.state.more_history
            && let Some(first) = self.state.messages.first()
        {
            json!({"conversation":id,"before":first.id})
        } else {
            return false;
        };
        if !self.call("get_messages", params) {
            return false;
        }
        self.reading.pending = Some(Destination::Page);
        self.page_changes.begin(id);
        true
    }

    pub(super) fn retry_without_anchor(&mut self) -> bool {
        let dest = self.reading.finish();
        if dest.is_some() {
            self.reading.activity.clear();
        }
        match dest {
            None => true,
            Some(Destination::Restore(_)) => {
                self.reading.forget(self.state.active);
                self.navigate(self.state.active, Destination::Unread)
            }
            Some(Destination::Locate(_)) if self.state.messages.is_empty() => {
                self.navigate(self.state.active, Destination::Unread)
            }
            Some(Destination::Locate(_)) if self.state.can_go_back => {
                self.reading.back.pop();
                self.state.can_go_back = !self.reading.back.is_empty();
                false
            }
            _ => false,
        }
    }

    pub(super) fn defer_new_message(&mut self, msg: &Message) -> bool {
        self.reading.newest = self.reading.newest.max(msg.id);
        self.state.more_newer && self.state.messages.last().is_some_and(|m| m.id < msg.id)
    }

    pub(super) fn adjust_unread(&mut self) {
        let first = self.state.first_unread;
        if first > 0 {
            self.state.first_unread = self
                .state
                .messages
                .iter()
                .find(|m| m.id >= first && !m.mine && m.revision != MessageRevision::Deleted)
                .map_or(0, |m| m.id);
        }
    }

    pub(super) fn receive_page(&mut self, p: &Value, r: &Value) {
        let Some(room) = p["conversation"].as_i64() else {
            return;
        };
        let dest = self.reading.finish();
        let before = p["before"].as_i64();
        let after = p["after"].as_i64();
        if self.state.active != room
            || dest.is_none()
            || (before.is_some() && before != self.state.messages.first().map(|m| m.id))
            || (after.is_some() && after != self.state.messages.last().map(|m| m.id))
        {
            self.page_changes.finish_reply(room);
            return;
        }
        let mut page: Vec<_> = r["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| self.resolve_message(v))
            .collect();
        self.reading.activity.clear();
        self.page_changes.finish_reply(room);
        let paged = before.is_some() || after.is_some();
        if after.is_none() {
            self.state.more_history = r["has_more"] == true;
        }
        if before.is_none() {
            self.state.more_newer = r["has_newer"] == true;
        }
        if paged {
            page.append(&mut self.state.messages);
            page.sort_by_key(|m| m.id);
            page.dedup_by_key(|m| m.id);
        } else {
            self.state.first_unread = r["first_unread"].as_i64().unwrap_or_default();
            if !self.state.more_newer
                && !self.state.messages.is_empty()
                && let Some(last) = page.last().map(|m| m.id)
            {
                page.extend(self.state.messages.drain(..).filter(|m| m.id > last));
            }
        }
        self.state.loading = false;
        let count = page.len();
        Message::group(&mut page, 0, count);
        self.state.selected.retain(|id| {
            page.binary_search_by_key(id, |m| m.id)
                .is_ok_and(|i| page[i].revision != MessageRevision::Deleted)
        });
        self.state.messages = page;
        self.adjust_unread();
        self.receipts.merge_history(r, self.state.user);
        self.sync_receipts();
        if !paged {
            let position = match dest {
                // 等待期间读者可能已经在先显示的内容里滚动。
                Some(Destination::Restore(_)) if self.reading.last_visible_top.is_some() => {
                    self.reading.top
                }
                Some(Destination::Restore(pos)) => pos,
                _ => Position {
                    message: p["around"].as_i64().unwrap_or(self.state.first_unread),
                    offset: 0,
                },
            };
            self.scroll_to(position);
        } else if self.reading.top.message > 0 {
            self.scroll_to(self.reading.top);
        }
        self.catch_up_after_page();
    }
    fn catch_up_after_page(&mut self) {
        if !self.state.more_newer {
            let newest = std::mem::take(&mut self.reading.newest);
            if self.state.messages.last().is_some_and(|m| m.id < newest) {
                self.state.more_newer = true;
                self.page(true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_and_reaction_revisions_survive_late_pages_but_not_retraction() {
        let mut chat = Chat::default();
        chat.set_active(7);
        chat.reading.pending = Some(Destination::Locate(9));
        let poll = |room, revision| {
            Event::Notification(
                "poll_updated".into(),
                json!({
                    "conversation":room,"message":9,"summary":{"revision":revision,"participants":revision}
                }),
            )
        };
        let reaction = |revision, users: Vec<i64>| {
            Event::Notification(
                "reaction".into(),
                json!({
                    "conversation":7,"message":9,"reaction_revision":revision,"reactions":[{"emoji":"👍","users":users}]
                }),
            )
        };
        chat.event(poll(7, 4));
        chat.event(poll(8, 7));
        chat.event(reaction(2, vec![1, 2]));
        let params = json!({"conversation":7,"around":9});
        let old = json!({"messages":[{"id":9,"conversation":7,"from":3,"content":"poll","text":"问题",
            "poll":{"revision":1,"participants":1},"reaction_revision":1,"reactions":[]}]});
        chat.receive_page(&params, &old);
        assert_eq!(chat.state.messages[0].activity, "投票 · 4 人参与　👍 2");
        chat.event(poll(7, 3));
        chat.event(reaction(1, vec![1]));
        chat.receive_page(&params, &old);
        assert_eq!(chat.state.messages[0].activity, "投票 · 4 人参与　👍 2");
        assert_eq!(chat.state.messages[0].body, "问题");
        assert_eq!(chat.state.anchor, 9);
        chat.event(Event::Notification(
            "message_updated".into(),
            json!({"conversation":7,"id":9,"deleted":true}),
        ));
        chat.event(reaction(3, vec![1]));
        chat.event(poll(7, 6));
        assert!(chat.state.messages[0].activity.is_empty());
        assert_eq!(chat.state.messages[0].body, "消息已撤回");
    }

    fn page(room: i64, ids: std::ops::RangeInclusive<i64>) -> Value {
        let rows: Vec<_> = ids
            .map(|id| json!({"id":id,"conversation":room,"from":2,"text":id.to_string()}))
            .collect();
        json!({"messages":rows})
    }

    fn online() -> (Chat, tokio::sync::mpsc::Receiver<Command>) {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        let (commands, sent) = tokio::sync::mpsc::channel(64);
        chat.session = Some(Session::new(
            Client::from_parts(commands, Default::default()),
            ReceiverStream::new(tokio::sync::mpsc::channel(1).1),
        ));
        chat.listed(&json!({"conversations":[
            {"kind":"group","id":7,"activity":9,"last":{"id":3}},
            {"kind":"group","id":8,"activity":5,"last":{"id":0}},
        ]}));
        (chat, sent)
    }

    #[test]
    fn reopening_a_room_shows_its_last_content_until_the_page_arrives() {
        let (mut chat, _sent) = online();
        let first = json!({"conversation":7});
        assert!(chat.dispatch(Action::Open { id: 7 }));
        assert!(chat.state.loading && chat.state.messages.is_empty());
        chat.receive_page(&first, &page(7, 1..=3));
        assert!(!chat.state.loading);
        assert!(chat.dispatch(Action::Open { id: 8 }));
        assert!(chat.state.loading, "首次打开的会话没有可先显示的内容");
        chat.receive_page(&json!({"conversation":8}), &json!({"messages":[]}));
        assert!(!chat.state.loading, "空会话读取完毕");

        assert!(chat.dispatch(Action::Open { id: 7 }));
        assert_eq!(chat.state.messages.len(), 3);
        assert!(!chat.state.loading && !chat.state.more_newer);
        assert!(!chat.dispatch(Action::Seen { id: 7, message: 3 }));
        chat.receive_page(&first, &page(7, 1..=3));
        assert_eq!(chat.state.messages.len(), 3);

        assert!(chat.dispatch(Action::Open { id: 8 }));
        chat.receive_page(&json!({"conversation":8}), &json!({"messages":[]}));
        for id in 4..=5 {
            chat.event(Event::Notification(
                "message".into(),
                json!({"id":id,"conversation":7,"from":2,"text":"新"}),
            ));
        }
        chat.event(Event::Conversation(
            json!({"kind":"group","id":7,"activity":11,"last":{"id":5}}),
        ));
        assert!(chat.dispatch(Action::Open { id: 7 }));
        assert_eq!(chat.state.messages.len(), 3);
        assert!(chat.state.more_newer, "离开期间的消息尚未补齐");
        chat.receive_page(&first, &page(7, 1..=5));
        assert_eq!(chat.state.messages.len(), 5);
        assert!(!chat.state.more_newer);

        assert!(chat.dispatch(Action::Open { id: 8 }));
        chat.event(Event::Notification(
            "message_updated".into(),
            json!({"conversation":7,"id":5,"deleted":true}),
        ));
        assert!(chat.dispatch(Action::Open { id: 7 }));
        assert!(chat.state.messages.is_empty(), "不能再次显示已撤回的正文");
    }

    #[test]
    fn long_sessions_keep_recent_messages_only_while_following_the_end() {
        let (mut chat, _sent) = online();
        assert!(chat.dispatch(Action::Open { id: 7 }));
        chat.receive_page(&json!({"conversation":7}), &page(7, 1..=3));
        let receive = |chat: &mut Chat, ids: std::ops::RangeInclusive<i64>| {
            for id in ids {
                chat.incoming(&json!({"id":id,"conversation":7,"from":2,"text":"新"}));
            }
        };
        receive(&mut chat, 4..=KEEP_MAX as i64);
        assert_eq!(chat.state.messages.len(), KEEP_MAX);
        chat.record_viewport(7, 2, 0, false);
        receive(&mut chat, 301..=310);
        assert_eq!(chat.state.messages.len(), 310, "正在读较早消息时不丢弃");
        chat.record_viewport(7, 310, 0, true);
        receive(&mut chat, 311..=311);
        assert_eq!(chat.state.messages.len(), KEEP);
        assert_eq!(chat.state.messages.last().unwrap().id, 311);
        assert!(chat.state.more_history);
    }

    #[test]
    fn notification_during_history_cannot_skip_a_gap_or_trigger_endless_fetches() {
        let mut chat = Chat::default();
        chat.set_active(7);
        chat.receive_page(
            &json!({"conversation":7}),
            &json!({"messages":[{"id":2,"from":1}],"has_newer":true}),
        );
        chat.incoming(&json!({"conversation":7,"id":5,"from":1}));
        assert_eq!(chat.state().messages.len(), 1);
        chat.receive_page(
            &json!({"conversation":7,"after":2}),
            &json!({"messages":[{"id":4,"from":1}]}),
        );
        assert!(chat.state().more_newer);
        chat.receive_page(
            &json!({"conversation":7,"after":4}),
            &json!({"messages":[]}),
        );
        assert!(!chat.state().more_newer);
    }
}
