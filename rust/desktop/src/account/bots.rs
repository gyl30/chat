use super::*;
use iced::widget::column;

pub(super) const LIST: &str = "bots";
const WIDTH: f32 = 460.;
const HEIGHT: f32 = 490.;
const NAME_LIMIT: usize = 32;
const DESCRIPTION_LIMIT: usize = 128;

pub(super) struct Bots {
    list: Vec<Value>,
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
            list: Vec::new(),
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
        self.list
            .iter()
            .map(|bot| row_id(number(&bot["id"])))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Create,
    Rotate(i64),
    Revoke(i64),
}

#[derive(Clone, Debug)]
pub enum Event {
    Loaded(u64, Answer),
    Select(i64),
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
                if change == Change::Create {
                    self.submit(Command::Refresh);
                }
                self.pick_row(None);
                return self.load_bots();
            }
            Event::Loaded(..) | Event::Changed(..) => {}
            Event::Select(bot) => self.pick_row(Some(row_id(bot))),
            Event::Name(value) => bots.name = limited(&value, NAME_LIMIT),
            Event::Description(value) => bots.description = limited(&value, DESCRIPTION_LIMIT),
            Event::Receive(on) => bots.receive = on,
            Event::Upload(on) => bots.upload = on,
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

    pub(super) fn bots_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let bots = &self.account.bots;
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
                .on_press(Event::Select(id).into());
            self.list_row(row, row_id(id), index == 0).into()
        });
        let ask = |label: &'static str, change: Option<Change>| {
            let confirm = change.map(|change| {
                Action::Ask(Confirm::new(
                    label,
                    "原密钥将立即失效，历史消息会保留。",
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
        let create =
            (idle && !bots.name.trim().is_empty()).then(|| Event::Change(Change::Create).into());
        let copy = bots.token.is_some().then(|| {
            kit.button("复制密钥并隐藏", Look::Plain)
                .width(Fill)
                .on_press(Event::CopyToken.into())
        });
        let spacing = f32::from(kit.metrics().dialog.spacing);
        let body = column![
            kit.scroll(column(rows)).id(LIST).width(Fill).height(Fill),
            row![ask("重新生成密钥", rotate), ask("撤销密钥", revoke)].spacing(spacing),
            kit.input("机器人名称", &bots.name)
                .on_input(|value| Event::Name(value).into()),
            kit.input("描述（可选）", &bots.description)
                .on_input(|value| Event::Description(value).into()),
            container(kit.checkbox(
                "允许接收我的消息",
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
            kit.button("创建机器人", Look::Plain)
                .width(Fill)
                .on_press_maybe(create),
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
