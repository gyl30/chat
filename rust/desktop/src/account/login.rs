use super::*;
use chat_ui_media::preferences::{default_server, recent_accounts, remember_login};
use iced::widget::column;
use iced::{Rectangle, widget::responsive};

/// 标题栏上「服务器设置」按钮的动作。
pub(crate) const TOGGLE_SERVER: AccountAction = AccountAction::Login(Event::ServerOptions);
const USERNAME: &str = "username";
const PASSWORD: &str = "password";
const SERVER: &str = "server";
/// 登录表单的宽度，包含左右留白。
const WIDTH: f32 = 370.;
const PAGE_TOP: f32 = 8.;
const PAGE_BOTTOM: f32 = 20.;
const STATUS_LINES: f32 = 3.;
const CHEVRON: u16 = 18;

/// XP 和 Platinum 的主按钮边框比登录输入框厚。
fn submit_height(kit: Kit) -> f32 {
    let border = kit.face(Look::Primary, kit::Status::Idle, false).border;
    f32::from(kit.metrics().auth.control) + 2. * border.width
}

#[derive(Default)]
pub(super) struct Form {
    password: String,
    pub recent: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Event {
    Username(String),
    Password(String),
    Server(String),
    ServerOptions,
    /// 选择最近账号。
    Choose(String),
    Submit,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Login(event).into()
    }
}

/// 启动后应输入的内容。
pub(crate) fn first_focus(account: &Account) -> &'static str {
    if account.username.is_empty() {
        USERNAME
    } else {
        PASSWORD
    }
}

impl Account {
    pub(crate) fn restore(server: Option<String>) -> Self {
        let recent = recent_accounts();
        Self {
            username: recent.first().cloned().unwrap_or_default(),
            login: Form {
                recent,
                ..Form::default()
            },
            server: server
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(default_server),
            ..Self::default()
        }
    }

    pub(crate) fn remember(&mut self) {
        remember_login(&self.username, self.server.trim());
        self.login.recent = recent_accounts();
    }

    pub(crate) fn forget_password(&mut self) {
        self.login.password.clear();
    }

    /// 退出登录后保留的内容。`failed` 表示没有登录成功。
    pub(crate) fn signed_out(self, failed: bool) -> Self {
        Self {
            registration: if failed {
                self.registration.failed()
            } else {
                Default::default()
            },
            server: self.server,
            username: self.username,
            server_options: self.server_options,
            login: self.login,
            turn: self.turn,
            ..Self::default()
        }
    }
}

impl App {
    /// 登录页上的进度文字，不是错误。
    pub(crate) fn show_status(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_error = false;
    }

    pub(super) fn connect(&mut self, login: Login) -> Task<Action> {
        self.status.clear();
        match Client::connect(login) {
            Ok((client, events)) => {
                self.client = Some(client);
                Task::run(batches::batches(events), Action::Events)
            }
            Err(e) => {
                self.fail(e);
                Task::none()
            }
        }
    }

    pub(super) fn login_update(&mut self, event: Event) -> Task<Action> {
        if self.client.is_some() || self.user != 0 {
            return Task::none();
        }
        let account = &mut self.account;
        match event {
            Event::Username(value) => account.username = value,
            Event::Password(value) => account.login.password = value,
            Event::Server(value) => account.server = value,
            Event::ServerOptions => {
                account.server_options = !account.server_options;
                return operation::focus(if account.server_options {
                    SERVER
                } else {
                    USERNAME
                });
            }
            Event::Choose(username) => {
                account.username = username;
                account.login.password.clear();
                self.status.clear();
                return operation::focus(PASSWORD);
            }
            Event::Submit if account.server.trim().is_empty() => {
                self.fail("请在服务器设置中填写连接地址");
            }
            Event::Submit if account.username.is_empty() => self.fail("请输入用户名"),
            Event::Submit => {
                let login = Login {
                    server: account.server.trim().into(),
                    username: account.username.clone(),
                    password: account.login.password.clone(),
                    register: false,
                };
                return self.connect(login);
            }
        }
        Task::none()
    }

    /// 表单上下的空白按 2:3 分配，取整后输入框的边线才清晰。
    pub fn login(&self) -> Ui<'_> {
        responsive(|page| {
            let top = self.login_top(page.height);
            column![space::vertical().height(top), self.login_form()].into()
        })
        .into()
    }

    fn login_top(&self, page_height: f32) -> f32 {
        let kit = self.kit();
        let sizes = &kit.metrics().auth;
        let control = f32::from(sizes.control) + 2.;
        let inputs = if self.account.server_options { 3. } else { 2. };
        let status = kit
            .wrapped_height(
                self.login_status(),
                Size::Meta,
                WIDTH - 2. * f32::from(sizes.padding),
            )
            .clamp(kit.line(Size::Meta), STATUS_LINES * kit.line(Size::Meta));
        let height = f32::from(sizes.avatar + sizes.avatar_gap)
            + inputs * control
            + submit_height(kit)
            + status
            + AUTH_LINK_HEIGHT
            + (inputs + 3.) * f32::from(sizes.spacing);
        let spare = page_height - PAGE_TOP - PAGE_BOTTOM - height;
        PAGE_TOP + (spare.max(0.) * 0.4).round()
    }

    fn login_status(&self) -> &str {
        if self.dialogs.contains(&Dialog::Registration) {
            ""
        } else {
            &self.status
        }
    }

    fn login_form(&self) -> Ui<'_> {
        let kit = self.kit();
        let account = &self.account;
        let sizes = &kit.metrics().auth;
        let height = f32::from(sizes.control) + 2.;
        let busy = self.client.is_some();
        let when = |event: Event| (!busy).then(|| Action::from(event));
        let password = kit.centered(kit.tall_input(
            "密码（留空可恢复已保存的登录）",
            &account.login.password,
            height,
        ));
        let password = kit
            .masked(password, &account.login.password)
            .id(PASSWORD)
            .with(|field| {
                field
                    .on_input_maybe((!busy).then_some(|value| Event::Password(value).into()))
                    .on_submit(Event::Submit.into())
            });
        let status = kit
            .tinted(
                self.login_status(),
                Size::Meta,
                if self.status_error {
                    kit.colors().danger
                } else {
                    kit.colors().text_secondary
                },
            )
            .align_x(Center);
        let submit = kit
            .button(if busy { "请稍候…" } else { "登录" }, Look::Primary)
            .width(Fill)
            .paint(move |status, focused| {
                let mut face = kit.face(Look::Primary, status, focused);
                if !focused
                    && let Some(iced::Background::Color(fill)) = face.background
                    && face.border.color.a == 0.
                {
                    let backdrop = rgb(kit.colors().canvas);
                    let blend = |fg: f32, bg: f32| (128. * fg + 127. * bg) / 255.;
                    face.border.color = iced::Color::from_rgb(
                        blend(fill.r, backdrop.r),
                        blend(fill.g, backdrop.g),
                        blend(fill.b, backdrop.b),
                    );
                }
                face
            })
            .height(submit_height(kit))
            .on_press_maybe(when(Event::Submit));
        let register = auth_link(kit, "注册账号")
            .on_press_maybe((!busy).then_some(Action::Show(Dialog::Registration)));
        let mut form = column![
            container(self.login_avatar())
                .padding(iced::Padding::ZERO.bottom(f32::from(sizes.avatar_gap))),
            self.username_field(height, !busy),
            password,
            container(status)
                .width(Fill)
                .align_x(Center)
                .height(iced::Length::Shrink)
                .max_height(STATUS_LINES * kit.line(Size::Meta)),
            submit,
            register,
        ]
        .align_x(Center)
        .spacing(f32::from(sizes.spacing));
        if account.server_options {
            let server = kit
                .tall_input("ws://服务器地址:端口/ws", &account.server, height)
                .id(SERVER)
                .with(|field| {
                    field.on_input_maybe((!busy).then_some(|value| Event::Server(value).into()))
                });
            form = form.push(server);
        }
        container(form.max_width(WIDTH).padding([0, sizes.padding]))
            .center_x(Fill)
            .into()
    }

    fn login_avatar(&self) -> Ui<'_> {
        let kit = self.kit();
        let side = kit.metrics().auth.avatar;
        let name = &self.account.username;
        if !name.is_empty() {
            return self.portrait(name, None, None, side, None);
        }
        let c = kit.colors();
        let radius = kit.metrics().radius.login_avatar;
        container(kit.glyph(icon!("chat"), 44, rgb(c.on_accent)))
            .center(f32::from(side))
            .style(move |_| {
                container::background(rgb(c.accent)).border(iced::border::rounded(radius))
            })
            .into()
    }

    /// 用户名输入框，右边的箭头列出最近账号。
    fn username_field(&self, height: f32, enabled: bool) -> Ui<'_> {
        let kit = self.kit();
        let account = &self.account;
        let field = kit
            .centered(kit.tall_input("用户名", &account.username, height))
            .id(USERNAME)
            .with(|field| {
                field.on_input_maybe(enabled.then_some(|value| Event::Username(value).into()))
            });
        if account.login.recent.is_empty() {
            return field.into();
        }
        let recent = account.login.recent.clone();
        let width = WIDTH - 2. * f32::from(kit.metrics().auth.padding);
        let glyph = kit.glyph(
            icon!("chevron-down"),
            CHEVRON,
            rgb(kit.colors().text_secondary),
        );
        let mut chevron = press(container(glyph).center(Fill))
            .width(f32::from(CHEVRON) + 16.)
            .height(height)
            .skip_focus();
        if enabled {
            chevron = chevron.on_press_at(move |spot| {
                let entries = recent
                    .iter()
                    .map(|name| Entry::plain(name, Event::Choose(name.clone()).into()).portrait())
                    .collect();
                let right = spot.bounds.x + spot.bounds.width;
                let bounds = Rectangle {
                    x: right - width,
                    width,
                    ..spot.bounds
                };
                Popup::wide(Spot { bounds, ..spot }, entries)
            });
        }
        stack![
            Ui::from(field),
            container(kit.tooltip(chevron, "选择最近账号")).align_right(Fill)
        ]
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_form_tracks_the_theme_control_heights() {
        use chat_theme::Preference::*;
        // 380×540 登录窗口，用户名框上沿及主按钮总高取自 Qt。
        for (appearance, input_y, button_height) in [
            (Light, 206., 44.),
            (Dark, 206., 44.),
            (Xp, 223., 31.),
            (Platinum, 223., 28.),
            (Aqua, 224., 26.),
        ] {
            let app = App {
                appearance,
                ..App::default()
            };
            let kit = app.kit();
            let bar = f32::from(kit.metrics().title_bar.height);
            let auth = &kit.metrics().auth;
            let offset = f32::from(auth.avatar + auth.avatar_gap + auth.spacing);
            assert_eq!(
                bar + app.login_top(540. - bar) + offset,
                input_y,
                "{appearance:?}"
            );
            assert_eq!(submit_height(kit), button_height);
        }
    }

    #[test]
    fn choosing_a_recent_account_clears_the_password() {
        let mut app = App::default();
        let _ = app.update(Event::Password("secret".into()).into());
        let _ = app.update(Event::Choose("小林".into()).into());
        assert_eq!(app.account.username, "小林");
        assert!(app.account.login.password.is_empty());
    }

    #[test]
    fn missing_fields_are_reported_before_connecting() {
        let mut app = App::default();
        let _ = app.update(Event::Submit.into());
        assert_eq!(app.message(), "请在服务器设置中填写连接地址");
        app.account.server = "ws://localhost/ws".into();
        let _ = app.update(Event::Password("secret".into()).into());
        let _ = app.update(Event::Submit.into());
        assert_eq!(app.message(), "请输入用户名");
        assert!(app.status_error && app.client.is_none());
        assert_eq!(app.account.login.password, "secret");
    }
}
