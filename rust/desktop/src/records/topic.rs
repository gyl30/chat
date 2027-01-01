use super::{MARGIN, RecordAction};
use crate::{
    appearance::rgb,
    kit::{Kit, Look, Size},
    view::{Ui, date},
    *,
};
use iced::{
    Center, Fill,
    widget::{column, rich_text, row, span, text},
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

    fn can_reply_in_topic(&self, mid: i64) -> bool {
        let state = &self.records.topic;
        if self.timeline.id != state.room
            || !self.can_post_to(state.room)
            || state.messages.is_empty()
        {
            return false;
        }
        let message = state.message(state.room, mid);
        // 打开话题时选中的原消息可能在更早的一页，其余回复只能来自已展示的消息。
        if mid == state.anchor {
            let original = find(&self.timeline.messages, mid);
            if original["deleted"] == true
                || original["conversation"]
                    .as_i64()
                    .is_some_and(|room| room != state.room)
            {
                return false;
            }
            if message.is_null() {
                return state.more && !original.is_null();
            }
        }
        !message.is_null() && message["deleted"] != true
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
            TopicAction::Earlier if state.more || !state.error.is_empty() => {
                return self.fetch_topic();
            }
            TopicAction::Refresh if !state.loading => return self.open_topic_again(),
            TopicAction::Reply(mid) if self.can_reply_in_topic(mid) => {
                self.change_draft(Action::Reply(mid));
                return self.close_top();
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
        if state.anchor == 0 {
            let input = kit
                .input("", &state.title)
                .id(TITLE)
                .on_input(|s| TopicAction::Title(s).into())
                .on_submit(TopicAction::Start.into());
            return kit.question(
                "发起话题",
                "输入 1 至 100 个字符的标题，将以「# 标题」发到群里",
                input,
                0.,
                TopicAction::Start.into(),
            );
        }
        let writable = self.timeline.id == state.room && self.can_post_to(state.room);
        let spacing = f32::from(kit.metrics().dialog.spacing);
        let mut area = column![].spacing(spacing).padding(MARGIN);
        if state.more || !state.error.is_empty() {
            let label = if state.error.is_empty() {
                "加载更早的回复"
            } else {
                "重试"
            };
            area = area.push(
                kit.button(label, Look::Plain)
                    .width(Fill)
                    .on_press_maybe((!state.loading).then_some(TopicAction::Earlier.into())),
            );
        }
        let rows = state.messages.iter().map(|m| topic_row(kit, m, writable));
        let list = column(rows)
            .spacing(Kit::wrapped_line(kit.px(Size::Body)))
            .padding([10, 11]);
        let history = kit::press(
            kit.scroll(list)
                .width(Fill)
                .height(Fill)
                .initial_y(f32::MAX),
        )
        .width(Fill)
        .height(Fill)
        .skip_focus()
        .paint(move |_, _| kit.area_face(false, false));
        let status = if state.loading {
            "加载中…".into()
        } else if !state.error.is_empty() {
            state.error.clone()
        } else if state.messages.is_empty() {
            "话题已不可见".into()
        } else {
            format!("已加载 {} 条消息", state.messages.len())
        };
        let reply = self.can_reply_in_topic(state.anchor);
        let footer = row![
            kit.text(status, Size::Body).width(Fill),
            kit.button("刷新", Look::Plain)
                .on_press_maybe((!state.loading).then_some(TopicAction::Refresh.into())),
            kit.button("回复原消息", Look::Plain)
                .on_press_maybe(reply.then_some(TopicAction::Reply(state.anchor).into()))
        ]
        .spacing(spacing)
        .align_y(Center);
        kit.dialog_box(
            column![
                kit.dialog_title("群话题", None),
                area.push(history).push(footer)
            ],
            520.,
            540.,
        )
    }
}

fn topic_row(kit: Kit, m: &Value, writable: bool) -> Ui<'_> {
    let mut header = vec![
        span(string(&m["username"])).font(kit.semibold_font()),
        span(format!(" · {}", date(&m["timestamp"], "%m-%d %H:%M"))),
    ];
    if writable && m["deleted"] != true {
        header.push(span(" · "));
        header.push(
            span("回复")
                .link(number(&m["id"]))
                .color(rgb(kit.colors().link))
                .underline(true),
        );
    }
    let line = Kit::wrapped_line(kit.px(Size::Body));
    let header = rich_text(header)
        .font(kit.regular_font())
        .size(kit.px(Size::Body))
        .line_height(text::LineHeight::Absolute(line.into()))
        .on_link_click(|mid| TopicAction::Reply(mid).into());
    let body = if m["deleted"] == true {
        chat_client::conversation_preview(m)
    } else if !string(&m["caption"]).is_empty() {
        string(&m["caption"]).to_owned()
    } else if m["attachment"].is_object() || m["content"] != "message" {
        chat_client::conversation_preview(m)
    } else {
        string(&m["text"]).to_owned()
    };
    column![
        header,
        kit.selectable(
            body,
            Size::Body,
            kit.regular_font(),
            kit.colors().text,
            false
        )
    ]
    .width(Fill)
    .into()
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
    fn original_can_precede_the_loaded_page_but_must_still_be_visible() {
        let mut app = group();
        app.timeline.messages = vec![
            json!({"id":1,"conversation":7}),
            json!({"id":2,"conversation":7}),
        ];
        let _ = app.open_topic(1);
        assert!(!app.can_reply_in_topic(1));
        let turn = app.records.topic.turn;
        app.records.topic.receive(
            turn,
            Ok(json!({"has_more":true,"messages":[
                {"id":3,"conversation":7,"reply":{"id":1}}
            ]})),
        );
        assert!(!app.can_reply_in_topic(2));
        app.timeline.id = 8;
        assert!(!app.can_reply_in_topic(1));
        app.timeline.id = 7;
        app.timeline.messages[0]["deleted"] = json!(true);
        assert!(!app.can_reply_in_topic(1));
        app.timeline.messages[0]["deleted"] = json!(false);
        let _ = app.topic_update(TopicAction::Reply(1));
        assert_eq!(app.drafts[&7].reply_to, 1);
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
