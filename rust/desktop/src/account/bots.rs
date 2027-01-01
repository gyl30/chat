mod bindings;
mod inbox;
use super::*;
use crate::media::MediaAction;
use bindings::Bindings;
use iced::widget::column;

pub(super) const LIST: &str = "bots";
const WIDTH: f32 = 460.;
const HEIGHT: f32 = 560.;
const NAME_LIMIT: usize = 32;
const DESCRIPTION_LIMIT: usize = 128;

pub(super) struct Bots {
    inbox: Option<Vec<inbox::Row>>,
    list: Vec<Value>,
    bindings: Option<Bindings>,
    name: String,
    description: String,
    receive: bool,
    upload: bool,
    attempt: Attempt,
    /// 刚生成的密钥，复制后立即清除。
    token: Option<String>,
    status: String,
}

impl Default for Bots {
    fn default() -> Self {
        Self {
            inbox: None,
            list: Vec::new(),
            bindings: None,
            name: String::new(),
            description: String::new(),
            receive: true,
            upload: true,
            attempt: Attempt::default(),
            token: None,
            status: String::new(),
        }
    }
}

impl Bots {
    fn idle(&self) -> bool {
        !self.attempt.busy() && self.token.is_none()
    }

    pub fn rows(&self) -> Vec<String> {
        if let Some(panel) = &self.bindings {
            return panel.rows();
        }
        if self.inbox.is_some() || !self.idle() {
            return vec![];
        }
        self.list
            .iter()
            .map(|bot| row_id(number(&bot["id"])))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Create,
    Update(i64),
    Delete(i64),
    Bind(i64),
    Unbind(i64, i64),
    Rotate(i64),
    Revoke(i64),
}

#[derive(Clone, Debug)]
pub enum Event {
    Inbox,
    RefreshInbox(u64),
    Entries(u64, Answer),
    Loaded(u64, Answer),
    Select(i64),
    New,
    OpenBindings(i64),
    Bindings(u64, Answer),
    Back,
    Alias(String),
    Send(bool),
    ClearAvatar(i64),
    Name(String),
    Description(String),
    Receive(bool),
    Upload(bool),
    Change(Change),
    Changed(u64, Change, Answer),
    CopyToken,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Bots(event).into()
    }
}

fn row_id(bot: i64) -> String {
    format!("bot:{bot}")
}

fn limited(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

impl App {
    pub(super) fn open_bots(&mut self) -> Task<Action> {
        self.pick_row(None);
        self.account.bots = Bots::default();
        self.load_bots()
    }

    fn load_bots(&mut self) -> Task<Action> {
        let turn = self.account.begin();
        self.account.bots.attempt = Attempt(Some(turn));
        self.request("list_bots", json!({}), move |result| {
            Event::Loaded(turn, result).into()
        })
    }

    fn selected_bot(&self) -> Option<&Value> {
        let current = self.picked_row()?;
        let bots = &self.account.bots.list;
        bots.iter()
            .find(|bot| row_id(number(&bot["id"])) == current)
    }

    pub(crate) fn select_current_bot(&mut self) {
        let id = self
            .picked_row()
            .and_then(|row| row.strip_prefix("bot:"))
            .and_then(|id| id.parse::<i64>().ok())
            .unwrap_or_default();
        let bots = &mut self.account.bots;
        if let Some(panel) = &mut bots.bindings {
            if let Some(bot) = bots.list.iter().find(|b| number(&b["id"]) == panel.bot) {
                panel.select(id, bot);
            }
            return;
        }
        let bot = bots
            .list
            .iter()
            .find(|b| number(&b["id"]) == id)
            .unwrap_or(&Value::Null);
        bots.name = string(&bot["name"]).into();
        bots.description = string(&bot["description"]).into();
        bots.receive = bot["can_receive"] != false;
        bots.upload = bot["can_upload"] != false;
    }

    fn change_bot(&mut self, change: Change) -> Task<Action> {
        let bots = &self.account.bots;
        let name = bots.name.trim();
        if !bots.idle() || (change == Change::Create && name.is_empty()) {
            return Task::none();
        }
        let (method, params) = match change {
            Change::Create => (
                "create_bot",
                json!({
                    "name":name,
                    "description":bots.description.trim(),
                    "can_receive":bots.receive,
                    "can_upload":bots.upload
                }),
            ),
            Change::Update(bot) => (
                "update_bot",
                json!({"bot_id":bot,"name":name,"description":bots.description.trim(),"can_receive":bots.receive,"can_upload":bots.upload}),
            ),
            Change::Delete(bot) => ("delete_bot", json!({"bot_id":bot})),
            Change::Bind(_) => {
                let Some(panel) = &bots.bindings else {
                    return Task::none();
                };
                ("set_bot_binding", panel.request())
            }
            Change::Unbind(bot, conversation) => (
                "remove_bot_binding",
                json!({"bot_id":bot,"conversation":conversation}),
            ),
            Change::Rotate(bot) => ("rotate_bot_token", json!({"bot_id":bot})),
            Change::Revoke(bot) => ("revoke_bot_token", json!({"bot_id":bot})),
        };
        let turn = self.account.begin();
        self.account.bots.attempt = Attempt(Some(turn));
        self.request(method, params, move |result| {
            Event::Changed(turn, change, result).into()
        })
    }

    pub(super) fn bots_update(&mut self, event: Event) -> Task<Action> {
        let bots = &mut self.account.bots;
        match event {
            Event::RefreshInbox(turn) if bots.inbox.is_none() || self.account.turn != turn => {}
            Event::Inbox | Event::RefreshInbox(_) if bots.idle() => {
                if bots.inbox.is_none() {
                    bots.inbox = Some(Vec::new());
                    bots.status = "正在加载…".into();
                }
                let turn = self.account.begin();
                self.account.bots.attempt = Attempt(Some(turn));
                return self.request("agent_inbox", json!({}), move |result| {
                    Event::Entries(turn, result).into()
                });
            }
            Event::Entries(turn, result) if bots.attempt.finish(turn) => {
                let (status, rows) = match result {
                    Ok(value) => inbox::present(items(&value["entries"])),
                    Err(reason) => (reason, Vec::new()),
                };
                bots.status = status;
                bots.inbox = Some(rows);
                return Task::perform(
                    async { tokio::time::sleep(std::time::Duration::from_secs(10)).await },
                    move |()| Event::RefreshInbox(turn).into(),
                );
            }
            Event::Inbox | Event::RefreshInbox(_) | Event::Entries(..) => {}
            Event::Loaded(turn, result) if bots.attempt.finish(turn) => {
                let status = match result {
                    Ok(reply) => {
                        bots.list = items(&reply["bots"]).to_vec();
                        "创建后可在聊天列表中与机器人私聊。".into()
                    }
                    Err(reason) => {
                        bots.list.clear();
                        reason
                    }
                };
                if bots.token.is_none() {
                    bots.status = status;
                }
                if self.picked_row().is_some() {
                    self.select_current_bot();
                }
            }
            Event::Changed(turn, change, result) if bots.attempt.finish(turn) => {
                let reply = match result {
                    Ok(reply) => reply,
                    Err(reason) => {
                        bots.status = reason;
                        return Task::none();
                    }
                };
                bots.status.clear();
                bots.token = reply["token"].as_str().map(str::to_owned);
                if bots.token.is_some() {
                    bots.name.clear();
                    bots.description.clear();
                    bots.status = "密钥只能复制一次，关闭窗口前请保存。".into();
                }
                if let Change::Bind(id) | Change::Unbind(id, _) = change {
                    return self.load_bindings(id);
                }
                if matches!(
                    change,
                    Change::Create | Change::Delete(_) | Change::Update(_)
                ) {
                    self.submit(Command::Refresh);
                }
                if matches!(change, Change::Create | Change::Delete(_)) {
                    self.pick_row(None);
                    self.select_current_bot();
                }
                return self.load_bots();
            }
            Event::Loaded(..) | Event::Changed(..) => {}
            Event::Select(bot) => {
                if bots.idle() {
                    self.pick_row(Some(row_id(bot)));
                    self.select_current_bot();
                }
            }
            Event::New => {
                self.pick_row(None);
                self.select_current_bot();
            }
            Event::OpenBindings(id) => return self.load_bindings(id),
            Event::Back => {
                if bots.inbox.take().is_some() {
                    bots.attempt = Attempt::default();
                    bots.status.clear();
                }
                if let Some(panel) = bots.bindings.take() {
                    bots.attempt = Attempt::default();
                    bots.status = "创建后可在聊天列表中与机器人私聊。".into();
                    self.pick_row(Some(row_id(panel.bot)));
                    self.select_current_bot();
                }
            }
            Event::ClearAvatar(id) => self.call("clear_avatar", json!({"bot_id":id})),
            Event::Bindings(turn, result) => {
                if bots.attempt.finish(turn)
                    && let Some(panel) = &mut bots.bindings
                {
                    match result {
                        Ok(data) => {
                            panel.data = data;
                            let rooms = items(&panel.data["targets"]);
                            let room = rooms
                                .iter()
                                .find(|room| number(&room["conversation"]) == panel.selected)
                                .or_else(|| rooms.first());
                            let selected = room.map(|room| row_id(number(&room["conversation"])));
                            self.pick_row(selected);
                            self.select_current_bot();
                        }
                        Err(error) => bots.status = error,
                    }
                }
            }
            Event::Alias(value) => {
                if let Some(panel) = &mut bots.bindings {
                    panel.alias = limited(&value, 32);
                }
            }
            Event::Send(on) => {
                if let Some(panel) = &mut bots.bindings {
                    panel.send = on;
                }
            }
            Event::Name(value) => bots.name = limited(&value, NAME_LIMIT),
            Event::Description(value) => bots.description = limited(&value, DESCRIPTION_LIMIT),
            Event::Receive(on) => {
                if let Some(panel) = &mut bots.bindings {
                    panel.receive = on;
                } else {
                    bots.receive = on;
                }
            }
            Event::Upload(on) => {
                if let Some(panel) = &mut bots.bindings {
                    panel.upload = on;
                } else {
                    bots.upload = on;
                }
            }
            Event::Change(change) => return self.change_bot(change),
            Event::CopyToken => {
                if let Some(token) = bots.token.take() {
                    bots.status = "密钥已复制，请妥善保存。".into();
                    return iced::clipboard::write(token);
                }
            }
        }
        Task::none()
    }

    fn agent_inbox_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let bots = &self.account.bots;
        let entries = bots.inbox.as_deref().unwrap_or_default();
        let rows = entries.iter().map(|entry| {
            press(passage(kit, &entry.title, Size::Body))
                .width(Fill)
                .padding([3, 3])
                .on_press_maybe(
                    (entry.task > 0).then_some(Action::Open(entry.conversation, Some(entry.task))),
                )
                .into()
        });
        let body = column![
            passage(kit, &bots.status, Size::Body),
            kit.scroll(Column::with_children(rows))
                .width(Fill)
                .height(Fill),
            kit.button("刷新", Look::Plain)
                .width(Fill)
                .on_press_maybe(bots.idle().then(|| Event::Inbox.into()))
        ]
        .spacing(f32::from(kit.metrics().dialog.spacing))
        .padding(MARGIN);
        kit.dialog_box(
            column![
                kit.dialog_title("Agent 收件箱", Some(Event::Back.into())),
                body
            ],
            WIDTH,
            HEIGHT,
        )
    }

    pub(super) fn bots_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let bots = &self.account.bots;
        if bots.inbox.is_some() {
            return self.agent_inbox_view();
        }
        if let Some(panel) = &bots.bindings {
            return self.bindings_view(panel);
        }
        let idle = bots.idle();
        let selected = self.selected_bot().filter(|_| idle);
        let rows = bots.list.iter().enumerate().map(|(index, bot)| {
            let id = number(&bot["id"]);
            let state = if bot["active"] == true {
                "已启用"
            } else {
                "已撤销"
            };
            let label = format!("{}  ·  #{id}  ·  {state}", string(&bot["name"]));
            let label = kit.tinted(label, Size::Body, kit.colors().text);
            let row = press(container(label).center_y(Fill))
                .width(Fill)
                .height(Kit::wrapped_line(kit.px(Size::Body)))
                .padding([0, 3])
                .on_press_maybe(idle.then(|| Event::Select(id).into()));
            self.list_row(row, row_id(id), index == 0).into()
        });
        let ask = |label: &'static str, change: Option<Change>| {
            let confirm = change.map(|change| {
                Action::Ask(Confirm::new(
                    label,
                    if matches!(change, Change::Delete(_)) {
                        "删除后密钥和全部授权立即失效，历史消息保留。"
                    } else {
                        "原密钥将立即失效，历史消息会保留。"
                    },
                    label,
                    Event::Change(change).into(),
                ))
            });
            kit.button(label, Look::Plain)
                .width(Fill)
                .on_press_maybe(confirm)
        };
        let id = |bot: &Value| number(&bot["id"]);
        let rotate = selected.map(|bot| Change::Rotate(id(bot)));
        let revoke = selected
            .filter(|bot| bot["active"] == true)
            .map(|bot| Change::Revoke(id(bot)));
        let current = selected.map(id);
        let save = (idle && !bots.name.trim().is_empty())
            .then(|| Event::Change(current.map_or(Change::Create, Change::Update)).into());
        let button = |label: &'static str, action: Option<Action>| {
            kit.button(label, Look::Plain)
                .width(Fill)
                .on_press_maybe(action)
        };
        let copy = bots.token.is_some().then(|| {
            kit.button("复制密钥并隐藏", Look::Plain)
                .width(Fill)
                .on_press(Event::CopyToken.into())
        });
        let spacing = f32::from(kit.metrics().dialog.spacing);
        let body = column![
            button("Agent 收件箱", idle.then(|| Event::Inbox.into())),
            kit.scroll(column(rows)).id(LIST).width(Fill).height(Fill),
            row![
                ask("重新生成密钥", rotate),
                ask("撤销密钥", revoke),
                ask("删除机器人", current.map(Change::Delete))
            ]
            .spacing(spacing),
            row![
                button(
                    "更换头像",
                    current.map(|id| Action::Media(MediaAction::ChooseBot(id)))
                ),
                button("清除头像", current.map(|id| Event::ClearAvatar(id).into())),
                button(
                    "群组与频道",
                    current.map(|id| Event::OpenBindings(id).into())
                )
            ]
            .spacing(spacing),
            kit.input("机器人名称", &bots.name)
                .on_input(|value| Event::Name(value).into()),
            kit.input("描述（可选）", &bots.description)
                .on_input(|value| Event::Description(value).into()),
            container(kit.checkbox(
                "允许接收私聊和已授权的群消息",
                bots.receive,
                Some(Event::Receive(!bots.receive).into()),
            ))
            .center_y(Kit::wrapped_line(kit.px(Size::Body))),
            container(kit.checkbox(
                "允许发送图片和文件",
                bots.upload,
                Some(Event::Upload(!bots.upload).into()),
            ))
            .center_y(Kit::wrapped_line(kit.px(Size::Body))),
            row![
                button(
                    if self.selected_bot().is_some() {
                        "保存修改"
                    } else {
                        "创建机器人"
                    },
                    save
                ),
                button("新建", current.map(|_| Event::New.into()))
            ]
            .spacing(spacing),
            passage(kit, &bots.status, Size::Body),
        ]
        .push(copy)
        .spacing(spacing)
        .padding(MARGIN);
        kit.dialog_box(
            column![kit.dialog_title("机器人", None), body],
            WIDTH,
            HEIGHT,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_refresh_keeps_tasks_visible_and_cannot_reopen_a_closed_inbox() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Bots));
        let _ = app.update(Event::Loaded(app.account.turn, Ok(json!({"bots":[]}))).into());
        let _ = app.update(Event::Inbox.into());
        let first = app.account.turn;
        let reply = json!({"entries":[{"bot_id":1,"conversation":5,"task":8,"name":"编译","session":"dev","online":true,"phase":"Running"}]});
        let _ = app.update(Event::Entries(first, Ok(reply.clone())).into());
        let _ = app.update(Event::RefreshInbox(first).into());
        let second = app.account.turn;
        assert!(second > first);
        assert_eq!(app.account.bots.inbox.as_ref().unwrap()[0].task, 8);
        let _ = app.update(Event::Back.into());
        let _ = app.update(Event::Entries(second, Ok(reply)).into());
        let _ = app.update(Event::RefreshInbox(second).into());
        assert!(app.account.bots.inbox.is_none());
        assert!(app.account.bots.idle());
    }

    #[test]
    fn binding_editor_preserves_bot_permissions_and_never_reads_channels() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Bots));
        let turn = app.account.turn;
        let list = json!({"bots":[{"id":4,"name":"构建","can_receive":true,"can_upload":true}]});
        let _ = app.update(Event::Loaded(turn, Ok(list)).into());
        let _ = app.update(Event::Select(4).into());
        assert_eq!(app.account.bots.name, "构建");
        let _ = app.update(Event::OpenBindings(4).into());
        let turn = app.account.turn;
        let targets = json!({"targets":[{"conversation":10,"title":"工作组","channel":false},{"conversation":20,"title":"频道","channel":true}],
                "bindings":[{"conversation":10,"alias":"Build","can_receive":true,"can_send":true,"can_upload":false}]});
        let _ = app.update(Event::Bindings(turn, Ok(targets)).into());
        let panel = app.account.bots.bindings.as_ref().unwrap();
        assert_eq!(
            panel.request(),
            json!({"bot_id":4,"conversation":10,"alias":"Build","can_receive":true,"can_send":true,"can_upload":false})
        );
        let _ = app.update(Event::Select(20).into());
        let panel = app.account.bots.bindings.as_ref().unwrap();
        assert_eq!(panel.request()["can_receive"], false);
        let _ = app.update(Event::Back.into());
        assert_eq!(app.account.bots.name, "构建");
        assert!(app.account.bots.receive);
    }

    #[test]
    fn a_new_token_blocks_other_actions_until_it_is_copied() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Bots));
        assert!(!app.account.bots.idle());
        let turn = app.account.turn;
        let list = json!({"bots":[{"id":4,"name":"构建","active":true}]});
        let _ = app.update(Event::Loaded(turn, Ok(list.clone())).into());
        assert_eq!(
            app.account.bots.status,
            "创建后可在聊天列表中与机器人私聊。"
        );
        let _ = app.update(Event::Name("名".repeat(40)).into());
        assert_eq!(app.account.bots.name.chars().count(), NAME_LIMIT);
        let _ = app.update(Event::Select(4).into());
        assert_eq!(app.selected_bot().map(|bot| number(&bot["id"])), Some(4));

        app.account.bots.attempt = Attempt(Some(90));
        let reply = json!({"token":"key"});
        let _ = app.update(Event::Changed(90, Change::Create, Ok(reply)).into());
        let turn = app.account.turn;
        let _ = app.update(Event::Loaded(turn, Ok(list)).into());
        assert!(app.account.bots.name.is_empty() && !app.account.bots.idle());
        assert_eq!(
            app.account.bots.status,
            "密钥只能复制一次，关闭窗口前请保存。"
        );
        let _ = app.update(Event::CopyToken.into());
        assert!(app.account.bots.idle());
        let _ = app.update(Action::Close);
        assert!(app.account.bots.list.is_empty());
    }
}
