use super::*;
use chat_client::channel::{Channel, ChannelPage};
use iced::{border, widget::column};

const LIST: &str = "channels";
const SEARCH: &str = "channels-search";
const ENTER: &str = "channels-enter";
const MARGIN: f32 = 8.;
const MAX_QUERY: usize = 256;
const FOCUS_HEIGHT: f32 = 265.;

/// 公开频道的列表，或一个频道的信息。
#[derive(Default)]
pub(crate) struct Channels {
    above: std::cell::Cell<f32>,
    turn: u64,
    /// 只显示这一个频道，0 表示浏览全部。
    pub(super) focus: i64,
    query: String,
    /// 当前列表对应的搜索词，翻页时继续使用。
    filter: String,
    list: Vec<Channel>,
    next: i64,
    selected: usize,
    status: String,
    busy: bool,
    /// 正在创建、订阅或删除，整个弹窗不可用。
    locked: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Query(String),
    Search,
    More,
    Loaded(u64, Answer),
    Select(usize),
    Activate(usize),
    Enter,
    Share,
    AskTitle,
    Create(String),
    Leave(&'static str),
    /// 操作完成，参数是需要打开的频道，0 表示不打开。
    Finished(u64, Result<i64, String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Channels(event).into()
    }
}

fn handle(id: i64) -> String {
    format!("@channel_{id}")
}

fn identity(channel: &Channel) -> String {
    let id = handle(channel.conversation);
    if channel.owner == 0 {
        id
    } else if channel.owner_username.is_empty() {
        format!("{id}  ·  用户 {}", channel.owner)
    } else {
        format!("{id}  ·  @{}", channel.owner_username)
    }
}

fn row_id(channel: &Channel) -> String {
    format!("channel:{}", channel.conversation)
}

impl Channels {
    fn receive(&mut self, turn: u64, result: Answer) {
        if turn != self.turn {
            return;
        }
        self.busy = false;
        let page = result.and_then(|page| {
            serde_json::from_value::<ChannelPage>(page).map_err(|_| "频道列表格式无效".into())
        });
        match page {
            Ok(page) => {
                self.list.extend(page.channels);
                self.next = page.next;
                self.status = if self.list.is_empty() {
                    "未找到公开频道".into()
                } else {
                    String::new()
                };
            }
            Err(reason) => self.status = reason,
        }
    }

    fn current(&self) -> Option<&Channel> {
        self.list.get(self.selected)
    }
}

impl App {
    fn describe_channel(&self, channel: &Channel) -> String {
        let role = if channel.owner == self.user {
            "我的频道  ·  "
        } else if channel.subscribed {
            "已订阅  ·  "
        } else {
            ""
        };
        format!(
            "{}   {}\n{role}{} 位订阅者",
            channel.title,
            identity(channel),
            channel.subscriber_count
        )
    }

    pub(super) fn open_channels(&mut self, focus: i64) -> Result<Task<Action>, &'static str> {
        if !self.connected {
            return Err("连接后可管理频道");
        }
        self.people.channels = Channels {
            focus,
            ..Channels::default()
        };
        if focus == 0 {
            return Ok(self.load_channels(false));
        }
        let room = find(&self.data.conversations, focus);
        let owner = self.access(focus) == chat_client::channel::Access::ChannelOwner;
        let channel = Channel {
            conversation: focus,
            title: string(&room["username"]).into(),
            owner: if owner { self.user } else { 0 },
            subscriber_count: number(&room["member_count"]).saturating_sub(1).max(0) as u64,
            subscribed: true,
            owner_username: String::new(),
        };
        self.people.channels.list.push(channel);
        Ok(Task::none())
    }

    pub(super) fn channels_offline(&mut self) {
        let focus = self.people.channels.focus;
        for dialog in [Dialog::Channels, Dialog::Room(focus)] {
            if self.dialogs.contains(&dialog) && (focus != 0 || dialog == Dialog::Channels) {
                self.close_dialogs();
            }
        }
    }

    pub(super) fn channel_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.people.channels.list.iter().map(row_id).collect(),
        }
    }

    /// 方向键移动后，选中项与当前行一致。
    pub(super) fn select_current_channel(&mut self) {
        let current = self.people.current.as_deref();
        let state = &mut self.people.channels;
        if let Some(index) = state
            .list
            .iter()
            .position(|channel| Some(row_id(channel).as_str()) == current)
        {
            state.selected = index;
            state.status.clear();
        }
    }

    fn load_channels(&mut self, more: bool) -> Task<Action> {
        let turn = self.people.next_turn();
        let state = &mut self.people.channels;
        let mut params = json!({"query":state.filter});
        if more {
            params["before"] = state.next.into();
        } else {
            let query = state.query.trim();
            if query.len() > MAX_QUERY {
                state.status = "搜索词过长，请缩短后重试".into();
                return Task::none();
            }
            state.filter = query.into();
            params["query"] = query.into();
            state.list.clear();
            state.next = 0;
            state.selected = 0;
        }
        state.turn = turn;
        state.busy = true;
        state.status = "正在加载…".into();
        let load = self.ask("list_channels", params, move |result| {
            PeopleAction::Channels(Event::Loaded(turn, result))
        });
        if more {
            load
        } else {
            Task::batch([
                load,
                super::rows::reset_scroll(LIST, &self.people.channels.above),
            ])
        }
    }

    /// 执行会关闭弹窗的操作，成功后打开 `opened` 从结果中取得的频道。
    fn change_channel(
        &mut self,
        method: &'static str,
        params: Value,
        opened: impl FnOnce(&Value) -> i64 + Send + 'static,
    ) -> Task<Action> {
        let turn = self.people.next_turn();
        let state = &mut self.people.channels;
        state.turn = turn;
        state.busy = true;
        state.locked = true;
        self.ask(method, params, move |result| {
            let result = result.map(|value| opened(&value));
            PeopleAction::Channels(Event::Finished(turn, result))
        })
    }

    pub(super) fn channels_update(&mut self, event: Event) -> Task<Action> {
        let state = &mut self.people.channels;
        match event {
            Event::Query(query) => state.query = query,
            Event::Search => return self.load_channels(false),
            Event::More => return self.load_channels(true),
            Event::Loaded(turn, result) => {
                if state.turn != turn {
                    return Task::none();
                }
                state.receive(turn, result);
                self.people.current = state.current().map(row_id);
                if let Some(id) = &self.people.current {
                    return operation::focus(id.clone());
                }
            }
            Event::Select(index) => {
                state.selected = index;
                state.status.clear();
                self.people.current = self.people.channels.current().map(row_id);
            }
            Event::Activate(index) => {
                state.selected = index;
                let Some(channel) = state.current().filter(|_| !state.busy) else {
                    return Task::none();
                };
                if channel.subscribed {
                    return self.channels_update(Event::Enter);
                }
                state.status = format!(
                    "「{}」 {}\n订阅后可查看全部历史消息，只有创建者可以发布。",
                    channel.title,
                    identity(channel)
                );
                return operation::focus(ENTER);
            }
            Event::Enter => {
                let Some(channel) = state.current() else {
                    return Task::none();
                };
                let id = channel.conversation;
                if channel.subscribed {
                    return self.open(id, None);
                }
                return self.change_channel(
                    "subscribe_channel",
                    json!({"conversation":id}),
                    move |_| id,
                );
            }
            Event::Share => {
                if let Some(channel) = state.current() {
                    let handle = handle(channel.conversation);
                    state.status = format!("已复制 {handle}");
                    return iced::clipboard::write(handle);
                }
            }
            Event::AskTitle => {
                return self.show(Dialog::Prompt(Prompt {
                    title: "创建公开频道".into(),
                    label: "频道名称".into(),
                    value: String::new(),
                    then: |_, title| Event::Create(title).into(),
                    subject: 0,
                }));
            }
            Event::Create(title) => {
                let title = title.trim();
                if !valid_title(title) {
                    state.status = "请输入有效的频道名称，最多 256 字节".into();
                    return Task::none();
                }
                return self.change_channel("create_channel", json!({"title":title}), |result| {
                    number(&result["conversation"])
                });
            }
            Event::Leave(method) => {
                if let Some(channel) = state.current() {
                    let params = json!({"conversation":channel.conversation});
                    return self.change_channel(method, params, |_| 0);
                }
            }
            Event::Finished(turn, result) if turn == state.turn => {
                state.busy = false;
                state.locked = false;
                let left = state.focus;
                let dialog = if left == 0 {
                    Dialog::Channels
                } else {
                    Dialog::Room(left)
                };
                let shown = self.dialogs.contains(&dialog);
                match result {
                    Ok(0) => {
                        if shown {
                            self.close_dialogs();
                        }
                        self.remove_conversation(left);
                    }
                    Ok(id) if shown => return self.open(id, None),
                    Ok(_) => {}
                    Err(reason) => self.people.channels.status = reason,
                }
            }
            Event::Finished(..) => {}
        }
        Task::none()
    }

    pub(super) fn channels_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.channels;
        let sizes = &kit.metrics().dialog;
        let browsing = state.focus == 0;
        let mut body = column![
            container(kit.text(
                "只有频道所有者可以发布消息。订阅后可查看全部历史。",
                Size::Body
            ))
            .padding(iced::Padding::ZERO.top(2).bottom(1))
        ]
        .spacing(f32::from(sizes.spacing))
        .padding(MARGIN)
        .height(Fill);
        if browsing {
            body = body.push(self.channel_search());
        }
        let rows = state
            .list
            .iter()
            .enumerate()
            .map(|(index, channel)| self.channel_row(index, channel));
        body = body
            .push(
                container(
                    kit.scroll(column(rows))
                        .id(LIST)
                        .remember_y(&state.above)
                        .width(Fill)
                        .height(Fill),
                )
                .padding(1),
            )
            .push(kit.text(state.status.as_str(), Size::Body))
            .push(self.channel_buttons());
        let (title, height) = if browsing {
            ("公开频道", self.list_height())
        } else {
            ("频道信息", FOCUS_HEIGHT)
        };
        kit.dialog_box(
            column![kit.dialog_title(title, None), body],
            f32::from(sizes.narrow_width) + 100.,
            height,
        )
    }

    fn channel_search(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.channels;
        let when = |event: Event| (!state.locked).then(|| event.into());
        row![
            kit.search(
                "搜索频道名称或 @channel_编号",
                &state.query,
                |field| {
                    let field = field.id(SEARCH);
                    if state.locked {
                        return field;
                    }
                    field
                        .on_input(|query| Event::Query(query).into())
                        .on_submit(Event::Search.into())
                }
            ),
            kit.button("搜索", Look::Plain)
                .on_press_maybe(when(Event::Search)),
            kit.button("创建频道", Look::Plain)
                .on_press_maybe(when(Event::AskTitle))
        ]
        .spacing(f32::from(kit.metrics().dialog.spacing))
        .align_y(Center)
        .into()
    }

    fn channel_row(&self, index: usize, channel: &Channel) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.channels;
        let c = kit.colors();
        let radius = kit.metrics().radius.medium;
        let selected = index == state.selected;
        let width = f32::from(kit.metrics().dialog.narrow_width) + 100. - 2. * MARGIN - 32.;
        let label = self.describe_channel(channel);
        let lines: Vec<_> = label
            .lines()
            .map(|line| kit.elide_middle(line, Size::Body, kit.regular_font(), width))
            .collect();
        let row = press(kit.text(lines.join("\n"), Size::Body))
            .width(Fill)
            .padding([11, 15])
            .on_press(Event::Select(index).into())
            .on_double(Event::Activate(index).into())
            .on_enter(Event::Activate(index).into())
            .paint(move |_, focused| crate::kit::Face {
                background: if selected || focused {
                    Some(rgb(c.selected).into())
                } else {
                    (index % 2 == 1).then(|| rgb(c.canvas).into())
                },
                border: border::rounded(if selected || focused { radius } else { 0 }),
                ..crate::kit::Face::default()
            });
        let row = if selected { row } else { row.skip_focus() };
        kit.tooltip(row.id(row_id(channel)).on_key(super::rows::list_key), label)
    }

    fn channel_buttons(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.channels;
        let idle = !state.busy;
        let button = |label, event: Event| {
            kit.button(label, Look::Plain)
                .on_press_maybe(idle.then(|| event.into()))
        };
        let channel = state.current();
        let subscribed = channel.is_some_and(|channel| channel.subscribed);
        let owned = channel.filter(|channel| channel.owner == self.user);
        let mut buttons = row![]
            .spacing(f32::from(kit.metrics().dialog.spacing))
            .align_y(Center);
        if state.next > 0 {
            buttons = buttons.push(button("加载更多", Event::More));
        }
        buttons = buttons.push(
            kit.button("复制标识", Look::Plain)
                .on_press_maybe((idle && channel.is_some()).then_some(Event::Share.into())),
        );
        if let Some(channel) = owned {
            let publish = Action::Show(Dialog::Publish(channel.conversation));
            buttons = buttons.push(
                kit.button("发布 API", Look::Plain)
                    .on_press_maybe(idle.then_some(publish)),
            );
        }
        buttons = buttons.push(space::horizontal());
        if let Some(channel) = channel.filter(|_| subscribed && state.focus != 0) {
            let leave = leave_channel(channel, owned.is_some());
            buttons = buttons.push(
                kit.button(leave.action.clone(), Look::Plain)
                    .on_press_maybe(idle.then_some(Action::Ask(leave))),
            );
        }
        let enter = if subscribed {
            "打开频道"
        } else {
            "订阅并打开"
        };
        buttons
            .push(
                kit.button(enter, Look::Primary)
                    .id(ENTER)
                    .on_press_maybe((idle && channel.is_some()).then_some(Event::Enter.into())),
            )
            .into()
    }
}

fn leave_channel(channel: &Channel, owner: bool) -> Confirm {
    let title = format!("{} #{}", channel.title, channel.conversation);
    if owner {
        Confirm::new(
            "删除频道",
            format!("确定删除「{title}」？所有订阅者都将失去访问权限，频道消息无法恢复。"),
            "删除频道",
            Event::Leave("delete_channel").into(),
        )
    } else {
        Confirm::new(
            "退订",
            format!("确定退订「{title}」？退订后将不再接收消息。"),
            "退订",
            Event::Leave("unsubscribe_channel").into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(ids: &[i64], next: i64) -> Answer {
        let channels: Vec<_> = ids
            .iter()
            .map(|id| {
                json!({"conversation":id,"owner":12,"subscribed":false,
                    "title":"开发日志","subscriber_count":3})
            })
            .collect();
        Ok(json!({"channels":channels,"next":next}))
    }

    fn ids(state: &Channels) -> Vec<i64> {
        state
            .list
            .iter()
            .map(|channel| channel.conversation)
            .collect()
    }

    #[test]
    fn a_reply_to_an_older_search_is_ignored() {
        let mut state = Channels {
            turn: 2,
            busy: true,
            ..Channels::default()
        };
        state.receive(1, page(&[9], 0));
        assert!(state.busy && state.list.is_empty());
        state.receive(2, page(&[3], 3));
        state.turn = 3;
        state.receive(3, page(&[1], 0));
        assert_eq!(ids(&state), [3, 1]);
        assert_eq!(state.next, 0);
    }

    #[test]
    fn a_failed_page_keeps_the_list_and_shows_the_reason() {
        let mut state = Channels::default();
        state.receive(0, page(&[3], 3));
        state.receive(0, Err("请求过于频繁".into()));
        assert_eq!(ids(&state), [3]);
        assert_eq!(state.status, "请求过于频繁");
        assert_eq!(state.next, 3);
    }

    #[test]
    fn a_late_unsubscribe_keeps_the_room_opened_since() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"kind":"group"}),
            json!({"id":8,"kind":"channel"}),
        ];
        app.timeline.id = 7;
        app.people.channels.focus = 8;
        let _ = app.channels_update(Event::Finished(0, Ok(0)));
        assert!(app.in_chat());
        assert_eq!(app.timeline.id, 7);
        assert_eq!(app.data.conversations.len(), 1);
    }

    #[test]
    fn confirmation_identifies_the_channel_and_its_consequence() {
        let channel = Channel {
            conversation: 8,
            title: "公告".into(),
            owner: 1,
            subscriber_count: 0,
            subscribed: true,
            owner_username: String::new(),
        };
        let removal = leave_channel(&channel, true);
        assert_eq!(removal.action, "删除频道");
        assert!(removal.text.contains("「公告 #8」") && removal.text.contains("无法恢复"));
        assert_eq!(leave_channel(&channel, false).action, "退订");
        assert_eq!(identity(&channel), "@channel_8  ·  用户 1");
    }
}
