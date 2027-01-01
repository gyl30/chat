use super::{GAP, MARGIN, RecordAction};
use crate::{
    kit::{Look, Size},
    view::{Ui, date},
    *,
};
use iced::{
    Center, Fill,
    widget::{column, row, space},
};

const TITLE: &str = "topic-title";

#[derive(Default)]
pub(crate) struct Topic {
    room: i64,
    anchor: i64,
    turn: u64,
    title: String,
    messages: Vec<Value>,
    more: bool,
    loading: bool,
    error: String,
    updates: Vec<Value>,
}

#[derive(Clone, Debug)]
pub(crate) enum TopicAction {
    Title(String),
    Start,
    Earlier,
    Refresh,
    Loaded(u64, Result<Value, String>),
    Reply(i64),
}

impl From<TopicAction> for Action {
    fn from(action: TopicAction) -> Self {
        Self::Record(RecordAction::Topic(action))
    }
}

impl Topic {
    fn root(&self) -> Option<Value> {
        let title = self.title.trim();
        if title.is_empty() || title.contains(['\n', '\r', '\0']) || title.chars().count() > 100 {
            return None;
        }
        Some(json!({"conversation":self.room,"text":format!("# {title}")}))
    }

    pub(crate) fn message(&self, room: i64, id: i64) -> &Value {
        if self.room == room {
            find(&self.messages, id)
        } else {
            &Value::Null
        }
    }

    fn merge(&mut self, incoming: &Value, allow_insert: bool) {
        let id = number(&incoming["id"]);
        if id <= 0 || incoming["conversation"] != self.room {
            return;
        }
        match self
            .messages
            .binary_search_by_key(&id, |row| number(&row["id"]))
        {
            Ok(index) => chat_client::merge::message(&mut self.messages[index], incoming),
            Err(index)
                if allow_insert
                    || !find(&self.messages, number(&incoming["reply"]["id"])).is_null() =>
            {
                self.messages.insert(index, incoming.clone());
            }
            _ => {}
        }
    }

    fn receive(&mut self, turn: u64, result: Result<Value, String>) {
        if !self.loading || turn != self.turn {
            return;
        }
        self.loading = false;
        let updates = std::mem::take(&mut self.updates);
        match result {
            Ok(page) => {
                let start = self.messages.first().map(|row| number(&row["id"]));
                for message in items(&page["messages"]) {
                    self.merge(message, true);
                }
                let first = self.messages.first().map(|row| number(&row["id"]));
                self.more = page["has_more"] == true && first.is_some() && first != start;
                for change in updates {
                    self.merge(&change, false);
                }
            }
            Err(reason) => self.error = reason,
        }
    }
}

impl App {
    pub(super) fn open_topic(&mut self, anchor: i64) -> Task<Action> {
        let room = self.timeline.id;
        if !self.connected
            || self.access(room) != Access::Group
            || (anchor == 0 && !self.can_post_to(room))
        {
            return Task::none();
        }
        self.records.topic = Topic {
            room,
            anchor,
            turn: self.records.topic.turn + 1,
            ..Topic::default()
        };
        self.push_dialog(Dialog::Topic(anchor));
        if anchor == 0 {
            operation::focus(TITLE)
        } else {
            self.fetch_topic()
        }
    }

    fn fetch_topic(&mut self) -> Task<Action> {
        let state = &mut self.records.topic;
        if state.loading || state.anchor <= 0 {
            return Task::none();
        }
        state.loading = true;
        state.error.clear();
        state.turn += 1;
        let turn = state.turn;
        let mut params = json!({"conversation":state.room,"thread":state.anchor});
        if let Some(first) = state.messages.first() {
            params["before"] = first["id"].clone();
        }
        self.request("get_messages", params, move |result| {
            TopicAction::Loaded(turn, result).into()
        })
    }

    pub(super) fn close_topic(&mut self) {
        let anchor = self.records.topic.anchor;
        self.close_from(&Dialog::Topic(anchor));
        self.records.topic = Topic {
            turn: self.records.topic.turn + 1,
            ..Topic::default()
        };
    }

    pub(super) fn topic_changed(&mut self, method: &str, p: &Value) {
        let state = &mut self.records.topic;
        if p["conversation"] != state.room {
            return;
        }
        if (method == "conversation_view" && p["action"] == "clear")
            || (method == "conversation" && p["removed"] == true)
        {
            self.close_topic();
        } else if state.anchor > 0 && matches!(method, "message" | "message_updated") {
            if state.loading && self.dialogs.contains(&Dialog::Topic(state.anchor)) {
                state.updates.push(p.clone());
            }
            if self.dialogs.contains(&Dialog::Topic(state.anchor)) || method == "message_updated" {
                state.merge(p, false);
            }
        }
    }

    pub(super) fn topic_update(&mut self, action: TopicAction) -> Task<Action> {
        let state = &self.records.topic;
        let room = state.room;
        if !self.dialogs.contains(&Dialog::Topic(state.anchor))
            || room != self.timeline.id
            || self.access(room) != Access::Group
        {
            return Task::none();
        }
        match action {
            TopicAction::Title(text) if state.anchor == 0 => self.records.topic.title = text,
            TopicAction::Start if state.anchor == 0 && self.can_post_to(room) => {
                if let Some(root) = state.root()
                    && self.submit(Command::Send(root, None))
                {
                    return self.close_top();
                }
            }
            TopicAction::Loaded(turn, result) => self.records.topic.receive(turn, result),
            TopicAction::Earlier if state.more => return self.fetch_topic(),
            TopicAction::Refresh if !state.loading => return self.open_topic_again(),
            TopicAction::Reply(mid) if self.can_post_to(room) => {
                let message = state.message(room, mid);
                if !message.is_null() && message["deleted"] != true {
                    self.change_draft(Action::Reply(mid));
                    return self.close_top();
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn open_topic_again(&mut self) -> Task<Action> {
        self.records.topic.messages.clear();
        self.records.topic.more = false;
        self.fetch_topic()
    }

    pub(super) fn topic_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.records.topic;
        let writable = self.timeline.id == state.room && self.can_post_to(state.room);
        let width = f32::from(kit.metrics().dialog.medium_width);
        if state.anchor == 0 {
            let start = (writable && state.root().is_some()).then_some(TopicAction::Start.into());
            let input = kit
                .input("话题标题", &state.title)
                .id(TITLE)
                .on_input(|s| TopicAction::Title(s).into())
                .on_submit(TopicAction::Start.into());
            let body = column![
                kit.dialog_title("发起话题", None),
                input,
                kit.secondary(
                    "最多 100 个字符。将以「# 标题」发布到群聊，保留当前输入。",
                    Size::Meta
                ),
                row![
                    space::horizontal(),
                    kit.button("取消", Look::Plain).on_press(Action::Close),
                    kit.button("发起话题", Look::Primary).on_press_maybe(start)
                ]
            ]
            .spacing(GAP)
            .padding(MARGIN);
            return kit.dialog_box(body, width, iced::Shrink);
        }
        let mut list = column![].spacing(GAP);
        if state.more {
            list = list.push(
                kit.button("加载更早的消息", Look::Plain)
                    .on_press_maybe((!state.loading).then_some(TopicAction::Earlier.into())),
            );
        }
        if !state.error.is_empty() {
            list = list.push(kit.secondary(&state.error, Size::Body));
        }
        if state.loading {
            list = list.push(kit.secondary("正在加载…", Size::Body));
        } else if state.messages.is_empty() && state.error.is_empty() {
            list = list.push(kit.secondary("暂无可查看的话题消息", Size::Body));
        }
        for m in &state.messages {
            let mid = number(&m["id"]);
            let parent = number(&m["reply"]["id"]);
            let mut label = format!(
                "{} · {} · #{mid}",
                name(m),
                date(&m["timestamp"], "%m-%d %H:%M")
            );
            if parent > 0 {
                label.push_str(&format!(" ↳ #{parent}"));
            }
            let meta = kit.secondary(label, Size::Meta).width(Fill);
            let reply = (writable && m["deleted"] != true).then(|| {
                kit.button("回复", Look::Plain)
                    .on_press(TopicAction::Reply(mid).into())
            });
            let body =
                if m["deleted"] == true || m["attachment"].is_object() || m["content"] != "message"
                {
                    chat_client::conversation_preview(m)
                } else {
                    string(&m["text"]).to_owned()
                };
            list = list
                .push(row![meta].push(reply).align_y(Center))
                .push(kit.text(body, Size::Body).width(Fill));
        }
        let footer = row![
            space::horizontal(),
            kit.button("刷新", Look::Plain)
                .on_press_maybe((!state.loading).then_some(TopicAction::Refresh.into())),
            kit.button("返回聊天", Look::Primary)
                .on_press(Action::Close)
        ];
        let body = column![
            kit.dialog_title("查看话题", None),
            kit.scroll(list).width(Fill).height(Fill),
            footer
        ]
        .spacing(GAP)
        .padding(MARGIN);
        kit.dialog_box(body, width, 540.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group() -> App {
        let mut app = App {
            connected: true,
            user: 1,
            ..App::default()
        };
        app.timeline.id = 7;
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        app.change_draft(Action::Compose("未发送的文字".into()));
        app
    }

    #[test]
    fn starting_a_topic_does_not_edit_the_composer() {
        let mut app = group();
        let _ = app.open_topic(0);
        let _ = app.topic_update(TopicAction::Title("  上线计划  ".into()));
        assert_eq!(
            app.records.topic.root(),
            Some(json!({"conversation":7,"text":"# 上线计划"}))
        );
        let _ = app.topic_update(TopicAction::Title(" ".into()));
        assert!(app.records.topic.root().is_none());
        assert_eq!(app.drafts[&7].text, "未发送的文字");
    }

    #[test]
    fn pages_merge_branches_and_reply_to_an_older_message_in_place() {
        let mut app = group();
        let _ = app.open_topic(4);
        let turn = app.records.topic.turn;
        let page = json!({"has_more":true,"messages":[
            {"id":3,"conversation":7,"reply":{"id":1}},
            {"id":4,"conversation":7,"reply":{"id":1}}
        ]});
        app.records.topic.receive(turn - 1, Ok(page.clone()));
        assert!(app.records.topic.messages.is_empty());
        app.records.topic.receive(turn, Ok(page));
        let _ = app.topic_update(TopicAction::Earlier);
        app.topic_changed(
            "message",
            &json!({"id":5,"conversation":7,"reply":{"id":4}}),
        );
        app.topic_changed(
            "message",
            &json!({"id":6,"conversation":7,"reply":{"id":2}}),
        );
        app.records.topic.receive(
            turn + 1,
            Ok(json!({"messages":[{"id":1,"conversation":7},{"id":3,"conversation":7}]})),
        );
        assert_eq!(
            app.records
                .topic
                .messages
                .iter()
                .map(|m| number(&m["id"]))
                .collect::<Vec<_>>(),
            [1, 3, 4, 5]
        );
        assert!(!app.records.topic.more);
        let _ = app.topic_update(TopicAction::Reply(1));
        assert!(app.dialogs.is_empty());
        assert_eq!(app.drafts[&7].reply_to, 1);
        assert_eq!(app.drafts[&7].text, "未发送的文字");
    }
}
