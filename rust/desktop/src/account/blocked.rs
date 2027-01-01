use super::*;
use crate::kit::Person;
use iced::widget::column;

pub(super) const LIST: &str = "blocked";
const WIDTH: f32 = 420.;
const HEIGHT: f32 = 440.;
const AVATAR: u16 = 40;

#[derive(Default)]
pub(super) struct Blocked {
    loaded: bool,
    attempt: Attempt,
}

#[derive(Clone, Debug)]
pub enum Event {
    Loaded(u64, Answer),
    Select(i64),
    Ask(i64),
    Unblock(i64),
    Finished(u64, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Blocked(event).into()
    }
}

fn row_id(user: i64) -> String {
    format!("blocked:{user}")
}

impl App {
    pub(super) fn open_blocked(&mut self) -> Task<Action> {
        self.pick_row(None);
        self.account.blocked = Blocked::default();
        self.load_blocked()
    }

    fn load_blocked(&mut self) -> Task<Action> {
        let turn = self.account.begin();
        self.account.blocked.attempt = Attempt(Some(turn));
        self.request("list_blocked_users", json!({}), move |result| {
            Event::Loaded(turn, result).into()
        })
    }

    pub(super) fn blocked_rows(&self) -> Vec<String> {
        self.data
            .blocks
            .iter()
            .map(|user| row_id(number(&user["id"])))
            .collect()
    }

    fn selected_blocked(&self) -> Option<&Value> {
        self.data
            .blocks
            .iter()
            .find(|user| self.picked_row() == Some(row_id(number(&user["id"])).as_str()))
    }

    pub(super) fn blocked_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Loaded(turn, result) if self.account.blocked.attempt.finish(turn) => {
                self.account.blocked.loaded = true;
                match result {
                    Ok(reply) => {
                        self.data.blocks = items(&reply["users"]).to_vec();
                        return self.observe_avatars(items(&reply["users"]));
                    }
                    Err(reason) => self.fail(reason),
                }
            }
            Event::Select(user) => self.pick_row(Some(row_id(user))),
            Event::Ask(id) => {
                let user = find(&self.data.blocks, id);
                let text = format!(
                    "取消拉黑 {}？对方将可以再次给你发消息、加你为好友或拉你进群。",
                    name(user)
                );
                return self.handle(Action::Ask(Confirm::new(
                    "取消拉黑",
                    text,
                    "取消拉黑",
                    Event::Unblock(id).into(),
                )));
            }
            Event::Unblock(user) if !self.account.blocked.attempt.busy() => {
                let turn = self.account.begin();
                self.account.blocked.attempt = Attempt(Some(turn));
                return self.request("unblock_user", json!({"user":user}), move |result| {
                    Event::Finished(turn, result.map(drop)).into()
                });
            }
            Event::Finished(turn, result) if self.account.blocked.attempt.finish(turn) => {
                match result {
                    Ok(()) => {
                        self.reload_contacts();
                        return self.load_blocked();
                    }
                    Err(reason) => self.fail(format!("取消拉黑失败：{reason}")),
                }
            }
            Event::Loaded(..) | Event::Unblock(_) | Event::Finished(..) => {}
        }
        Task::none()
    }

    pub(super) fn blocked_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.account.blocked;
        let rows = &self.data.blocks;
        let content: Ui<'_> = if rows.is_empty() && !state.loaded {
            container(kit.loading("正在加载黑名单…"))
                .center(Fill)
                .into()
        } else if rows.is_empty() {
            kit.empty_state(
                Some(icon!("ban")),
                "黑名单为空",
                "在用户资料页选择“拉黑”后，对方会出现在这里",
                Vec::new(),
            )
        } else {
            let rows = rows
                .iter()
                .enumerate()
                .map(|(index, user)| self.blocked_row(user, index == 0));
            kit.scroll(column(rows)).id(LIST).height(Fill).into()
        };
        let selected = self
            .selected_blocked()
            .filter(|_| self.connected && !state.attempt.busy())
            .map(|user| Event::Ask(number(&user["id"])).into());
        let button = kit.button("取消拉黑", Look::Plain).on_press_maybe(selected);
        let body = column![
            kit.secondary(
                "被拉黑的用户无法给你发消息、加你为好友或拉你进群，你也不能给对方发消息。",
                Size::Meta,
            ),
            content,
            container(button).align_right(Fill),
        ]
        .spacing(f32::from(kit.metrics().dialog.spacing))
        .padding(MARGIN);
        kit.dialog_box(
            column![kit.dialog_title("黑名单", None), body],
            WIDTH,
            HEIGHT,
        )
    }

    fn blocked_row<'a>(&'a self, user: &'a Value, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let id = number(&user["id"]);
        let row = kit
            .person(Person {
                avatar: self.list_avatar(name(user), id, AVATAR),
                avatar_size: AVATAR,
                on_avatar: None,
                name: name(user).to_owned(),
                about: format!("@{}", string(&user["username"])),
                about_color: kit.colors().text_secondary,
                online: false,
                trailing: None,
                height: kit.metrics().list.user_row_height,
                width: WIDTH - 2. * MARGIN,
            })
            .on_press(Event::Select(id).into());
        self.list_row(row, row_id(id), first).into()
    }
}
