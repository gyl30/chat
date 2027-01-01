use super::*;
use chat_ui_media::preferences::publish_url;
use iced::widget::column;

const MARGIN: f32 = 8.;
const MAX_NAME: usize = 128;

/// 频道的发布地址和密钥。新密钥只保存在这里，关闭弹窗后不再可见。
#[derive(Default)]
pub(crate) struct Publish {
    above: std::cell::Cell<f32>,
    turn: u64,
    room: i64,
    url: String,
    keys: Vec<Value>,
    selected: Option<i64>,
    name: String,
    secret: String,
    status: String,
    busy: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Loaded(u64, Answer),
    Changed(u64, Answer),
    Name(String),
    Select(i64),
    Create,
    Revoke(i64),
    TakeSecret,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Publish(event).into()
    }
}

impl Publish {
    fn idle(&self) -> bool {
        !self.busy && self.secret.is_empty()
    }

    fn can_create(&self) -> bool {
        let name = self.name.trim();
        self.idle() && !name.is_empty() && name.len() <= MAX_NAME
    }
}

impl App {
    pub(super) fn open_publish(&mut self, room: i64) -> Task<Action> {
        self.people.publish = Publish {
            room,
            url: publish_url(&self.account.server, room).unwrap_or_default(),
            ..Publish::default()
        };
        self.load_keys()
    }

    /// 弹窗关闭后清除只显示一次的密钥。
    pub(crate) fn forget_publish_secret(&mut self) {
        if !self.people.publish.secret.is_empty()
            && !self
                .dialogs
                .contains(&Dialog::Publish(self.people.publish.room))
        {
            self.people.publish = Publish::default();
        }
    }

    fn load_keys(&mut self) -> Task<Action> {
        let params = json!({"conversation":self.people.publish.room});
        self.ask_keys("list_publish_keys", params, Event::Loaded)
    }

    fn ask_keys(
        &mut self,
        method: &'static str,
        params: Value,
        then: fn(u64, Answer) -> Event,
    ) -> Task<Action> {
        let turn = self.people.next_turn();
        self.people.publish.turn = turn;
        self.people.publish.busy = true;
        self.ask(method, params, move |result| {
            PeopleAction::Publish(then(turn, result))
        })
    }

    pub(super) fn publish_update(&mut self, event: Event) -> Task<Action> {
        let state = &mut self.people.publish;
        let room = state.room;
        match event {
            Event::Loaded(turn, _) | Event::Changed(turn, _) if turn != state.turn => {}
            Event::Loaded(_, result) => {
                state.busy = false;
                state.selected = None;
                match result {
                    Ok(result) => state.keys = items(&result["keys"]).to_vec(),
                    Err(reason) => {
                        state.keys.clear();
                        state.status = reason;
                    }
                }
            }
            Event::Changed(_, Ok(result)) => {
                state.status.clear();
                if let Some(secret) = result["token"].as_str() {
                    state.secret = secret.into();
                    state.name.clear();
                    state.status = "密钥仅显示一次，请立即保存。".into();
                }
                return self.load_keys();
            }
            Event::Changed(_, Err(reason)) => {
                state.busy = false;
                state.status = reason;
            }
            Event::Name(name) => state.name = name,
            Event::Select(key) => state.selected = Some(key),
            Event::Create if state.can_create() => {
                let params = json!({"conversation":room,"name":state.name.trim()});
                return self.ask_keys("create_publish_key", params, Event::Changed);
            }
            Event::Create => {}
            Event::Revoke(key) => {
                let params = json!({"conversation":room,"key_id":key});
                return self.ask_keys("revoke_publish_key", params, Event::Changed);
            }
            Event::TakeSecret => {
                state.status = "密钥已复制，请妥善保存".into();
                return iced::clipboard::write(std::mem::take(&mut state.secret));
            }
        }
        Task::none()
    }

    pub(super) fn publish_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.publish;
        let wide = |label, action: Option<Action>| {
            kit.button(label, Look::Plain)
                .width(Fill)
                .on_press_maybe(action)
        };
        let revoke = state.selected.filter(|_| state.idle()).map(|key| {
            Action::Ask(Confirm::new(
                "撤销密钥",
                "使用该密钥的程序将无法继续发布。",
                "撤销",
                Event::Revoke(key).into(),
            ))
        });
        let keys = kit
            .scroll(column(state.keys.iter().map(|key| self.key_row(key))))
            .remember_y(&state.above)
            .width(Fill)
            .height(Fill);
        let mut body = column![
            kit.read_only("", &state.url),
            wide(
                "复制发布地址",
                Some(PeopleAction::Copy(state.url.clone()).into())
            ),
            keys,
            wide("撤销所选密钥", revoke),
            kit.input("密钥名称", &state.name)
                .on_input(|name| Event::Name(name).into())
                .on_submit(Event::Create.into()),
            wide(
                "创建密钥",
                state.can_create().then_some(Event::Create.into())
            ),
            kit.text(state.status.as_str(), Size::Body),
        ]
        .spacing(f32::from(kit.metrics().dialog.spacing))
        .padding(MARGIN);
        if !state.secret.is_empty() {
            body = body
                .push(kit.read_only("", &state.secret))
                .push(wide("复制密钥并隐藏", Some(Event::TakeSecret.into())));
        }
        kit.dialog_box(
            column![kit.dialog_title("频道发布 API", None), body],
            460.,
            390.,
        )
    }

    fn key_row(&self, key: &Value) -> Ui<'_> {
        let kit = self.kit();
        let id = number(&key["key_id"]);
        let used = if number(&key["last_used_at"]) > 0 {
            date(&key["last_used_at"], "%Y-%m-%d %H:%M")
        } else {
            "尚未使用".into()
        };
        let label = format!("{} · {used}", string(&key["name"]));
        press(kit.text(label, Size::Body))
            .width(Fill)
            .padding([3, 4])
            .on_press(Event::Select(id).into())
            .paint(kit.list_row(self.people.publish.selected == Some(id)))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secret_is_shown_once_and_forgotten_with_the_dialog() {
        let mut app = App {
            dialogs: vec![Dialog::Publish(8)],
            ..App::default()
        };
        app.people.publish.room = 8;
        app.people.publish.name = "机器人".into();
        assert!(app.people.publish.can_create());
        let _ = app.publish_update(Event::Changed(0, Ok(json!({"token":"密钥"}))));
        assert_eq!(app.people.publish.secret, "密钥");
        assert!(!app.people.publish.idle());
        app.forget_publish_secret();
        assert_eq!(app.people.publish.secret, "密钥");
        app.close_dialogs();
        app.forget_publish_secret();
        assert!(app.people.publish.secret.is_empty());
    }

    #[test]
    fn a_key_needs_a_short_visible_name() {
        let mut state = Publish {
            name: "  ".into(),
            ..Publish::default()
        };
        assert!(!state.can_create());
        state.name = "名".repeat(MAX_NAME / 3 + 1);
        assert!(!state.can_create());
        state.name = "构建".into();
        assert!(state.can_create());
        state.busy = true;
        assert!(!state.can_create());
    }
}
