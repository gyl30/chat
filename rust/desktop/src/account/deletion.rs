use super::*;
use iced::widget::column;

const PASSWORD: &str = "deletion-password";
const WARNING: &str = "注销后账号将被永久删除，无法恢复：\n· 好友、群聊、收藏和草稿将被删除；\n· 你是群主的群会转让给其他成员；\n· 聊天记录中你发过的消息会保留，并显示为「已注销用户」。";

#[derive(Default)]
pub(super) struct Form {
    password: String,
    error: String,
    attempt: Attempt,
}

impl Form {
    fn ready(&self) -> bool {
        !self.attempt.busy() && chat_protocol::valid_password(&self.password)
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Password(String),
    Submit,
    Finished(u64, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Deletion(event).into()
    }
}

impl App {
    pub(super) fn open_deletion(&mut self) -> Task<Action> {
        self.account.deletion = Form::default();
        operation::focus(PASSWORD)
    }

    pub(super) fn deletion_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Password(value) => self.account.deletion.password = value,
            Event::Submit if self.account.deletion.ready() => {
                let turn = self.account.begin();
                let form = &mut self.account.deletion;
                form.attempt = Attempt(Some(turn));
                form.error.clear();
                let params = json!({"password":form.password});
                return self.request("delete_account", params, move |result| {
                    Event::Finished(turn, result.map(drop)).into()
                });
            }
            Event::Submit => {}
            Event::Finished(turn, result) => {
                let form = &mut self.account.deletion;
                if form.attempt.finish(turn)
                    && let Err(reason) = result
                {
                    form.password.clear();
                    form.error = reason;
                    return operation::focus(PASSWORD);
                }
            }
        }
        Task::none()
    }

    pub(super) fn deletion_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let form = &self.account.deletion;
        let font = kit.regular_font();
        let width = WARNING
            .lines()
            .map(|line| kit.width(line, Size::Body, font).ceil())
            .fold(0., f32::max);
        let label = "当前密码";
        let field = secret(
            kit,
            PASSWORD,
            &form.password,
            !form.attempt.busy(),
            |value| AccountAction::Deletion(Event::Password(value)),
        )
        .on_submit(Event::Submit.into());
        form_dialog(
            kit,
            "注销账号",
            width,
            column![
                passage(kit, WARNING, Size::Body),
                labelled(kit, label, kit.width(label, Size::Body, font).ceil(), field),
            ]
            .push(problem(kit, &form.error)),
            [
                form_button(
                    kit,
                    "永久注销",
                    // 不可用时 Qt 不再使用红色按钮的样式。
                    if form.ready() {
                        Look::Danger
                    } else {
                        Look::Plain
                    },
                    form.ready().then(|| Event::Submit.into()),
                ),
                form_button(kit, "取消", Look::Plain, Some(Action::Close)),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_password_is_cleared_and_explained() {
        let mut app = App {
            user: 1,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::DeleteAccount));
        assert!(!app.account.deletion.ready());
        let _ = app.update(Event::Password("wrong".into()).into());
        assert!(app.account.deletion.ready());
        app.account.deletion.attempt = Attempt(Some(7));
        assert!(!app.account.deletion.ready());
        let _ = app.update(Event::Finished(7, Err("密码错误".into())).into());
        assert!(app.account.deletion.password.is_empty());
        assert_eq!(app.account.deletion.error, "密码错误");
    }
}
