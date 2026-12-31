use super::*;
use iced::widget::column;

const CURRENT: &str = "current-password";
const LABELS: f32 = 70.;
const WIDTH: f32 = 280.;

#[derive(Default)]
pub(super) struct Form {
    current: String,
    new: String,
    repeat: String,
    error: String,
}

#[derive(Clone, Debug)]
pub enum Event {
    Current(String),
    New(String),
    Repeat(String),
    Submit,
    Finished(u64, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Password(event).into()
    }
}

impl App {
    pub(super) fn open_password(&mut self) -> Task<Action> {
        self.account.password = Form::default();
        operation::focus(CURRENT)
    }

    fn may_change_password(&self) -> bool {
        let form = &self.account.password;
        !self.account.sessions.action.busy()
            && [&form.current, &form.new, &form.repeat]
                .iter()
                .all(|value| !value.is_empty())
    }

    pub(super) fn password_update(&mut self, event: Event) -> Task<Action> {
        let ready = self.may_change_password();
        let form = &mut self.account.password;
        match event {
            Event::Current(value) => form.current = value,
            Event::New(value) => form.new = value,
            Event::Repeat(value) => form.repeat = value,
            Event::Submit if !ready => {}
            Event::Submit
                if form.new != form.repeat || !chat_protocol::valid_password(&form.new) =>
            {
                form.error = "两次输入的新密码须一致，且不超过 72 个 UTF-8 字节。".into();
            }
            Event::Submit => {
                let form = std::mem::take(form);
                let params = json!({"current_password":form.current,"new_password":form.new});
                let turn = self.begin_session_action();
                return self.request("change_password", params, move |result| {
                    Event::Finished(turn, result.map(drop)).into()
                });
            }
            Event::Finished(turn, Ok(())) => {
                self.remove_dialog(&Dialog::Password);
                return self.session_action_finished(turn, "密码已修改，其他会话已退出".into());
            }
            Event::Finished(turn, Err(reason)) => {
                if self.account.sessions.action.finish(turn) {
                    form.error = reason;
                }
            }
        }
        Task::none()
    }

    pub(super) fn password_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let form = &self.account.password;
        let line = |label, id, value: &str, change: fn(String) -> AccountAction| {
            let field = secret(kit, id, value, true, change).on_submit(Event::Submit.into());
            labelled(kit, label, LABELS, field)
        };
        form_dialog(
            kit,
            "修改密码",
            WIDTH,
            column![
                passage(
                    kit,
                    "修改密码后，其他登录会话会退出，当前会话保持登录。",
                    Size::Body
                ),
                line("当前密码", CURRENT, &form.current, |value| {
                    AccountAction::Password(Event::Current(value))
                }),
                line("新密码", "new-password", &form.new, |value| {
                    AccountAction::Password(Event::New(value))
                }),
                line("确认新密码", "repeat-password", &form.repeat, |value| {
                    AccountAction::Password(Event::Repeat(value))
                }),
            ]
            .push(problem(kit, &form.error)),
            [
                form_button(
                    kit,
                    "修改密码",
                    Look::Plain,
                    self.may_change_password().then(|| Event::Submit.into()),
                ),
                form_button(kit, "Cancel", Look::Plain, Some(Action::Close)),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_must_match_and_are_forgotten_when_the_dialog_closes() {
        let mut app = App {
            user: 1,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Password));
        for event in [
            Event::Current("old".into()),
            Event::New("new".into()),
            Event::Repeat("old".into()),
            Event::Submit,
        ] {
            let _ = app.update(event.into());
        }
        assert!(
            app.account
                .password
                .error
                .starts_with("两次输入的新密码须一致")
        );
        let _ = app.update(Action::Close);
        assert!(app.account.password.current.is_empty());
        assert!(app.account.password.new.is_empty());
    }
}
