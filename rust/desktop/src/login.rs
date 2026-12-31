use super::*;
use crate::view::*;
use chat_ui_media::preferences::{default_server, recent_accounts, remember_login};
use iced::{
    Center, Fill, FillPortion,
    widget::{button, column, container, pick_list, space, svg, text, text_input},
};

#[derive(Default)]
pub(super) struct Registration {
    previous: String,
    pub confirm: String,
}

impl Account {
    pub(super) fn restore(server: Option<String>) -> Self {
        let recent = recent_accounts();
        Self {
            username: recent.first().cloned().unwrap_or_default(),
            recent,
            server: server
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(default_server),
            ..Self::default()
        }
    }

    pub(super) fn remember(&mut self) {
        remember_login(self.username.trim(), self.server.trim());
        self.recent = recent_accounts();
    }

    fn credentials(&mut self) -> Result<Login, &'static str> {
        if let Some(form) = &mut self.registration {
            chat_client::validate_registration(&self.username, &self.password, &form.confirm)?;
            form.confirm.clear();
        }
        Ok(Login {
            server: self.server.trim().into(),
            username: self.username.trim().into(),
            password: std::mem::take(&mut self.password),
            register: self.registration.is_some(),
        })
    }
}

impl App {
    pub(super) fn connect(&mut self) -> Task<Action> {
        self.status.clear();
        let login = match self.account.credentials() {
            Ok(login) => login,
            Err(reason) => {
                self.fail(reason);
                return Task::none();
            }
        };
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

    /// 登录页上的进度文字，不是错误。
    pub(super) fn show_status(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.status_error = false;
    }

    pub(super) fn toggle_registration(&mut self) -> Task<Action> {
        if self.client.is_some() || self.user != 0 {
            return Task::none();
        }
        self.status.clear();
        self.account.password.clear();
        if let Some(form) = self.account.registration.take() {
            self.account.username = form.previous;
        } else {
            self.account.registration = Some(Registration {
                previous: std::mem::take(&mut self.account.username),
                ..Registration::default()
            });
        }
        operation::focus("username")
    }

    pub(super) fn select_account(&mut self, username: String) -> Task<Action> {
        if self.client.is_some() || self.account.registration.is_some() {
            return Task::none();
        }
        self.status.clear();
        self.account.username = username;
        self.account.password.clear();
        operation::focus("password")
    }

    pub fn login(&self) -> Ui<'_> {
        let account = &self.account;
        let metrics = &self.skin().metrics;
        let auth = &metrics.auth;
        let control = f32::from(auth.control);
        let size = f32::from(metrics.font.title);
        let busy = self.client.is_some();
        let register = account.registration.is_some();
        let field = |placeholder, value, field| {
            input(placeholder, value, field)
                .align_x(Center)
                .size(size)
                .padding([((control - size * 1.3) / 2.).max(2.), 8.])
                .style(|theme: &Theme, status| text_input::Style {
                    background: rgb(skin(theme).colors.panel).into(),
                    ..input_style(theme, status)
                })
        };
        let icon = svg(svg::Handle::from_memory(
            &include_bytes!("../../../qt/resources/icons/chat.svg")[..],
        ))
        .width(44)
        .height(44)
        .style(|t, _| svg::Style {
            color: Some(rgb(skin(t).colors.on_accent)),
        });
        let identity: Ui<'_> = if !account.username.is_empty() && !register {
            self.avatar_sized(&account.username, 0, false, auth.avatar)
        } else {
            container(icon)
                .center(f32::from(auth.avatar))
                .style(|t| {
                    panel(
                        rgb(skin(t).colors.accent),
                        skin(t).metrics.radius.login_avatar.into(),
                    )
                })
                .into()
        };
        let mut form = column![
            container(identity).padding(iced::Padding::ZERO.bottom(f32::from(auth.avatar_gap)))
        ]
        .align_x(Center)
        .spacing(f32::from(auth.spacing));
        let submit = button(
            container(
                text(if busy {
                    "正在连接…"
                } else if register {
                    "创建账号"
                } else {
                    "登录"
                })
                .font(BOLD)
                .size(size),
            )
            .center_x(Fill)
            .center_y(control),
        )
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            border: iced::border::rounded(skin(theme).metrics.radius.medium),
            ..button::primary(theme, status)
        })
        .on_press_maybe((!busy).then_some(Action::Connect));
        form = form.push(
            field("用户名", &account.username, Field::Username)
                .id("username")
                .on_submit(Action::Tab(false)),
        );
        if !register && !account.recent.is_empty() {
            form = form.push(
                pick_list(
                    account.recent.as_slice(),
                    None::<String>,
                    Action::SelectAccount,
                )
                .placeholder("选择最近账号")
                .style(|theme, status| pick_list::Style {
                    placeholder_color: secondary(theme),
                    background: rgb(skin(theme).colors.panel).into(),
                    ..pick_list::default(theme, status)
                })
                .width(Fill)
                .text_size(size)
                .padding(7),
            );
        }
        form = form.push(
            field(
                if register {
                    "密码"
                } else {
                    "密码（留空可恢复已保存的登录）"
                },
                &account.password,
                Field::Password,
            )
            .id("password")
            .secure(true)
            .on_submit(if register {
                Action::Tab(false)
            } else {
                Action::Connect
            }),
        );
        if let Some(registration) = &account.registration {
            form = form.push(
                field("确认密码", &registration.confirm, Field::ConfirmPassword)
                    .secure(true)
                    .on_submit(Action::Connect),
            );
        }
        form = form
            .push(
                container(
                    text(&self.status)
                        .size(f32::from(metrics.font.meta))
                        .style(|t| text::Style {
                            color: Some(rgb(if self.status_error {
                                skin(t).colors.danger
                            } else {
                                skin(t).colors.text_secondary
                            })),
                        }),
                )
                .center_y(if register { 36 } else { 20 }),
            )
            .push(submit)
            .push(
                button(
                    text(if register {
                        "返回登录"
                    } else {
                        "注册账号"
                    })
                    .size(size),
                )
                .style(|theme: &Theme, status| button::Style {
                    text_color: rgb(skin(theme).colors.link),
                    ..button::text(theme, status)
                })
                .on_press_maybe((!busy).then_some(Action::ToggleRegistration)),
            );
        if account.server_options {
            form = form.push(field("服务器地址", &account.server, Field::Server).id("server"));
        }
        let side = auth.padding + metrics.window.resize_border;
        container(
            column![
                space::vertical().height(FillPortion(2)),
                form,
                space::vertical().height(FillPortion(3))
            ]
            .align_x(Center),
        )
        .padding(iced::Padding::from([0, side]).top(8).bottom(20))
        .center(Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_accounts_clears_secrets_and_registration_starts_empty() {
        let mut app = App::default();
        app.account.password = "secret".into();
        let _ = app.update(Action::SelectAccount("小林".into()));
        assert_eq!(app.account.username, "小林");
        assert!(app.account.password.is_empty());
        let _ = app.update(Action::ToggleRegistration);
        assert!(app.account.username.is_empty());
        let _ = app.update(Action::SelectAccount("其他人".into()));
        assert!(app.account.username.is_empty());
        let _ = app.update(Action::Escape);
        assert_eq!(app.account.username, "小林");
    }

    #[test]
    fn a_mismatched_registration_stays_local_and_cancel_discards_passwords() {
        let mut app = App::default();
        let _ = app.update(Action::ToggleRegistration);
        let _ = app.update(Action::Input(Field::Username, "小林".into()));
        let _ = app.update(Action::Input(Field::Password, "pass".into()));
        let _ = app.update(Action::Input(Field::ConfirmPassword, "oops".into()));
        let _ = app.update(Action::Connect);
        assert_eq!(app.message(), "两次输入的密码不一致");
        assert!(app.client.is_none());
        let _ = app.update(Action::Escape);
        assert!(app.account.registration.is_none());
        assert!(app.account.password.is_empty());
    }
}
