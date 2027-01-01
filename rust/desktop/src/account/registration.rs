use super::*;
use iced::widget::column;

const USERNAME: &str = "new-username";
const WIDTH: f32 = 370.;
const PADDING: f32 = 36.;

#[derive(Default)]
pub(super) struct Form {
    username: String,
    password: String,
    confirm: String,
    /// 正在注册的用户名。
    pending: Option<String>,
}

impl Form {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// 注册失败，保留已经填写的内容。
    pub fn failed(self) -> Self {
        Self {
            pending: None,
            ..self
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Username(String),
    Password(String),
    Confirm(String),
    Submit,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Registration(event).into()
    }
}

impl Account {
    /// 登录成功。注册的账号从此就是当前账号。
    pub(crate) fn signed_in(&mut self) {
        if let Some(username) = std::mem::take(&mut self.registration).pending {
            self.username = username;
        }
        self.forget_password();
    }

    pub(crate) fn registering(&self) -> bool {
        self.registration.busy()
    }
}

impl App {
    pub(super) fn open_registration(&mut self) -> Task<Action> {
        self.account.registration = Form::default();
        self.show_status("");
        operation::focus(USERNAME)
    }

    pub(super) fn registration_update(&mut self, event: Event) -> Task<Action> {
        if self.client.is_some() || self.user != 0 {
            return Task::none();
        }
        let server = self.account.server.trim().to_owned();
        let form = &mut self.account.registration;
        match event {
            Event::Username(value) => form.username = value,
            Event::Password(value) => form.password = value,
            Event::Confirm(value) => form.confirm = value,
            Event::Submit => {
                if server.is_empty() {
                    self.fail("请先在登录页的服务器设置中填写连接地址");
                    return Task::none();
                }
                let valid = chat_client::validate_registration(
                    &form.username,
                    &form.password,
                    &form.confirm,
                );
                if let Err(reason) = valid {
                    self.fail(reason);
                    return Task::none();
                }
                let login = Login {
                    server,
                    username: form.username.clone(),
                    password: form.password.clone(),
                    register: true,
                };
                form.pending = Some(form.username.clone());
                let task = self.connect(login);
                if self.client.is_none() {
                    self.account.registration.pending = None;
                }
                return task;
            }
        }
        Task::none()
    }

    pub(super) fn registration_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let form = &self.account.registration;
        let busy = self.client.is_some();
        let field = |label, placeholder, value: &str, change: fn(String) -> Event| {
            let input = kit.input(placeholder, value).with(|field| {
                field
                    .on_input_maybe((!busy).then_some(move |value| change(value).into()))
                    .on_submit(Event::Submit.into())
            });
            (passage(kit, label, Size::Body), input)
        };
        let (name_label, name) = field("用户名", "用户名", &form.username, Event::Username);
        let (password_label, password) = field("密码", "密码", &form.password, Event::Password);
        let (confirm_label, confirm) =
            field("确认密码", "再次输入密码", &form.confirm, Event::Confirm);
        let fields = column![
            name_label,
            name.id(USERNAME),
            password_label,
            kit.masked(password, &form.password),
            confirm_label,
            kit.masked(confirm, &form.confirm),
        ]
        .spacing(f32::from(kit.metrics().auth.form_spacing));
        let status = kit
            .tinted(
                self.status.as_str(),
                Size::Meta,
                if self.status_error {
                    kit.colors().danger
                } else {
                    kit.colors().text_secondary
                },
            )
            .width(Fill);
        let create = kit
            .button("创建账号", Look::Primary)
            .width(Fill)
            .on_press_maybe((!busy).then_some(Event::Submit.into()));
        let back = kit
            .button("返回登录", Look::Link)
            .on_press_maybe((!busy).then_some(Action::Close));
        // 登录窗口比弹窗窄，缩短右边的留白，输入框的宽度不变。
        let window = self.window.width - 2. * f32::from(kit.metrics().popup.margin);
        let width = WIDTH.min(window);
        let content = column![fields, status, create, container(back).center_x(Fill)]
            .spacing(f32::from(kit.metrics().auth.spacing))
            .padding(iced::Padding::new(PADDING).right((PADDING - WIDTH + width).max(0.)));
        kit.dialog_box(
            column![kit.dialog_title("注册", None), content],
            width,
            iced::Shrink,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mismatched_registration_stays_local_and_closing_discards_it() {
        let mut app = App::default();
        app.account.username = "小林".into();
        app.account.server = "ws://localhost/ws".into();
        app.fail("用户名或密码错误");
        let _ = app.update(Action::Show(Dialog::Registration));
        assert!(app.message().is_empty() && !app.status_error);
        for event in [
            Event::Username("新人".into()),
            Event::Password("pass".into()),
            Event::Confirm("oops".into()),
            Event::Submit,
        ] {
            let _ = app.update(event.into());
        }
        assert_eq!(app.message(), "两次输入的密码不一致");
        assert!(app.client.is_none() && !app.account.registering());
        assert_eq!(app.account.registration.password, "pass");
        let _ = app.update(Action::Escape);
        assert!(app.dialogs.is_empty() && app.message().is_empty());
        assert!(app.account.registration.password.is_empty());
        assert_eq!(app.account.username, "小林");
    }

    #[test]
    fn a_failed_registration_keeps_the_form_and_a_successful_one_signs_in() {
        let mut app = App::default();
        let _ = app.update(Action::Show(Dialog::Registration));
        app.account.registration = Form {
            username: "新人".into(),
            password: "pass".into(),
            confirm: "pass".into(),
            pending: Some("新人".into()),
        };
        let failed = chat_client::Ending::Failed("用户名已存在".into());
        let _ = app.update(Action::Events(vec![chat_client::Event::LoggedOut(failed)]));
        assert_eq!(app.dialog(), Some(&Dialog::Registration));
        assert_eq!(app.message(), "用户名已存在");
        assert_eq!(app.account.registration.password, "pass");
        assert!(!app.account.registering());
        app.account.registration.pending = Some("新人".into());
        let _ = app.update(Action::Events(vec![chat_client::Event::Online(5)]));
        assert!(app.dialogs.is_empty());
        assert_eq!(app.account.username, "新人");
    }
}
