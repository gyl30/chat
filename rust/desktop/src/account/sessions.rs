use super::*;
use crate::kit::Glyph;
use iced::widget::column;

pub(super) const LIST: &str = "sessions";
const HEIGHT: f32 = 470.;
const HEADING: f32 = 34.;
const ROW: f32 = 58.;

#[derive(Default)]
pub(super) struct Sessions {
    list: Vec<Value>,
    loading: Attempt,
    pub action: Attempt,
    status: String,
}

impl Sessions {
    fn others(&self) -> impl Iterator<Item = &Value> {
        self.list
            .iter()
            .filter(|session| session["current"] != true)
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Refresh,
    Loaded(u64, Answer),
    Select(i64),
    Menu(i64, Spot),
    AskRevoke(i64),
    Revoke(i64),
    RevokeOthers,
    /// 成功后显示的文字，以及操作的结果。
    Finished(u64, &'static str, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Sessions(event).into()
    }
}

fn row_id(session: i64) -> String {
    format!("session:{session}")
}

/// 客户端类型显示的名称和图标。
fn platform(client_type: &str) -> (String, Glyph) {
    let lower = client_type.to_lowercase();
    let words: Vec<_> = lower.split_whitespace().collect();
    if words == ["ios"] {
        return ("iOS".into(), icon!("phone"));
    }
    let title = match words.as_slice() {
        ["linux", .., "desktop"] => "Linux 桌面端",
        ["winnt", .., "desktop"] => "Windows 桌面端",
        ["darwin", .., "desktop"] => "macOS 桌面端",
        ["freebsd", .., "desktop"] => "FreeBSD 桌面端",
        [.., "desktop"] => "桌面端",
        _ if client_type.is_empty() => "未知客户端",
        _ => client_type,
    };
    (title.into(), icon!("monitor"))
}

impl App {
    pub(super) fn open_sessions(&mut self) -> Task<Action> {
        self.pick_row(None);
        self.account.sessions = Sessions::default();
        self.load_sessions()
    }

    pub(super) fn load_sessions(&mut self) -> Task<Action> {
        let turn = self.account.begin();
        self.account.sessions.loading = Attempt(Some(turn));
        self.request("list_login_sessions", json!({}), move |result| {
            Event::Loaded(turn, result).into()
        })
    }

    pub(super) fn session_rows(&self) -> Vec<String> {
        let sessions = &self.account.sessions;
        let current = sessions.list.iter().filter(|s| s["current"] == true);
        current
            .chain(sessions.others())
            .map(|session| row_id(number(&session["id"])))
            .collect()
    }

    pub(super) fn begin_session_action(&mut self) -> u64 {
        let turn = self.account.begin();
        self.account.sessions.action = Attempt(Some(turn));
        turn
    }

    fn revoke(&mut self, method: &'static str, params: Value, done: &'static str) -> Task<Action> {
        if self.account.sessions.action.busy() {
            return Task::none();
        }
        let turn = self.begin_session_action();
        self.request(method, params, move |result| {
            Event::Finished(turn, done, result.map(drop)).into()
        })
    }

    pub(super) fn sessions_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Refresh => return self.load_sessions(),
            Event::Loaded(turn, result) => {
                if self.account.sessions.loading.finish(turn) {
                    match result {
                        Ok(reply) => {
                            self.account.sessions.list = items(&reply["sessions"]).to_vec();
                        }
                        Err(reason) => self.account.sessions.status = reason,
                    }
                }
            }
            Event::Select(id) => self.pick_row(Some(row_id(id))),
            Event::Menu(id, spot) if !self.account.sessions.action.busy() => {
                self.pick_row(Some(row_id(id)));
                let revoke = Entry::plain("退出设备", Event::AskRevoke(id).into());
                return self.handle(Popup::at_cursor(spot, vec![revoke]));
            }
            Event::Menu(..) => {}
            Event::AskRevoke(id) => {
                let sessions = &self.account.sessions;
                let Some(session) = sessions.others().find(|session| session["id"] == id) else {
                    return Task::none();
                };
                if !sessions.action.busy() {
                    let device = string(&session["device_name"]);
                    self.push_dialog(Dialog::Confirm(Confirm::new(
                        "退出设备",
                        format!("退出「{device}」的登录会话？"),
                        "退出设备",
                        Event::Revoke(id).into(),
                    )));
                }
            }
            Event::Revoke(id) => {
                return self.revoke(
                    "revoke_login_session",
                    json!({"session":id}),
                    "该会话已退出",
                );
            }
            Event::RevokeOthers => {
                return self.revoke("revoke_other_login_sessions", json!({}), "其他会话已退出");
            }
            Event::Finished(turn, done, result) => {
                if !self.account.sessions.action.finish(turn) {
                    return Task::none();
                }
                let password = self.dialog() == Some(&Dialog::Password);
                if let Err(reason) = result {
                    if password {
                        self.account.password.error.clone_from(&reason);
                    }
                    self.account.sessions.status = reason;
                } else {
                    if password {
                        self.remove_dialog(&Dialog::Password);
                    }
                    self.account.sessions.status = done.into();
                    return self.load_sessions();
                }
            }
        }
        Task::none()
    }

    pub(super) fn sessions_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let sessions = &self.account.sessions;
        let idle = !sessions.action.busy();
        let mut list = column![].width(Fill);
        if !sessions.list.is_empty() {
            list = list.push(heading(kit, "当前设备"));
            for session in sessions.list.iter().filter(|s| s["current"] == true) {
                list = list.push(self.session_row(session));
            }
            list = list.push(heading(kit, "其他设备"));
            for session in sessions.others() {
                list = list.push(self.session_row(session));
            }
        }
        let others = sessions.others().next().is_some();
        if !sessions.list.is_empty() && !others {
            let height = f32::from(kit.metrics().list.sessions_placeholder_height);
            list = list.push(
                container(
                    column![
                        kit.glyph(icon!("monitor"), 32, rgb(kit.colors().text_muted)),
                        kit.secondary("没有其他已登录的设备", Size::Body)
                    ]
                    .spacing(8)
                    .align_x(Center),
                )
                .center_x(Fill)
                .center_y(height),
            );
        }
        let button = |label, look, action: Action| {
            kit.button(label, look)
                .on_press_maybe(idle.then_some(action))
        };
        let revoke = Action::Ask(Confirm::new(
            "退出其他设备",
            "退出所有其他会话，保留当前会话？",
            "退出其他设备",
            Event::RevokeOthers.into(),
        ));
        let mut buttons = row![button(
            "修改密码",
            Look::Plain,
            Action::Show(Dialog::Password)
        )]
        .spacing(SPACING);
        if others {
            buttons = buttons.push(button("退出其他所有设备", Look::Plain, revoke));
        }
        let buttons = buttons
            .push(space::horizontal())
            .push(
                kit.button("刷新", Look::Plain)
                    .on_press(Event::Refresh.into()),
            )
            .push(button(
                "注销账号",
                Look::Danger,
                Action::Show(Dialog::DeleteAccount),
            ));
        let status = (!sessions.status.is_empty()).then(|| kit.text(&sessions.status, Size::Body));
        let body = column![kit.scroll(list).id(LIST).height(Fill), buttons]
            .push(status)
            .spacing(SPACING)
            .padding(MARGIN);
        kit.dialog_box(
            column![kit.dialog_title("账号安全与登录设备", None), body],
            f32::from(kit.metrics().dialog.medium_width),
            HEIGHT,
        )
    }

    fn session_row(&self, session: &Value) -> Ui<'_> {
        let kit = self.kit();
        let id = number(&session["id"]);
        let (platform, icon) = platform(string(&session["client_type"]));
        let active = date(&session["last_seen"], "%Y-%m-%d %H:%M:%S");
        let room = f32::from(kit.metrics().dialog.medium_width) - 2. * MARGIN - 47. - 8.;
        let name = string(&session["device_name"]);
        let labels = column![
            kit.semibold(
                kit.elide(name, Size::Title, kit.semibold_font(), room),
                Size::Title
            )
            .color(rgb(kit.colors().text)),
            kit.secondary(format!("{platform} · 最近活动 {active}"), Size::Meta),
        ];
        let content = row![
            kit.glyph(icon, 24, rgb(kit.colors().accent)),
            space::horizontal().width(11),
            labels
        ]
        .align_y(Center);
        let row = press(container(content).center_y(Fill))
            .width(Fill)
            .height(ROW)
            .padding([0, 12])
            .on_press(Event::Select(id).into());
        let row = if session["current"] == true {
            row
        } else {
            row.on_double(Event::AskRevoke(id).into())
                .on_enter(Event::AskRevoke(id).into())
                .on_context(move |spot| Event::Menu(id, spot).into())
        };
        self.list_row(row, row_id(id), session["current"] == true)
            .into()
    }
}

fn heading(kit: Kit, label: &str) -> Ui<'_> {
    container(kit.secondary(label, Size::Body))
        .center_y(HEADING)
        .padding([0, 10])
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_types_get_the_names_qt_shows() {
        for (client, shown) in [
            ("iOS", "iOS"),
            ("linux desktop", "Linux 桌面端"),
            ("WinNT Desktop", "Windows 桌面端"),
            ("plan9 desktop", "桌面端"),
            ("desktop", "桌面端"),
            ("", "未知客户端"),
            ("CLI", "CLI"),
        ] {
            assert_eq!(platform(client).0, shown);
        }
    }

    #[test]
    fn old_password_results_cannot_close_a_new_password_form() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Sessions));
        let _ = app.update(Action::Show(Dialog::Password));
        let old = app.begin_session_action();
        let _ = app.update(Action::Close);
        let _ = app.update(Action::Close);
        let _ = app.update(Action::Show(Dialog::Sessions));
        let _ = app.update(Action::Show(Dialog::Password));
        let current = app.begin_session_action();
        let _ = app.update(Event::Finished(old, "完成", Ok(())).into());
        assert_eq!(app.dialog(), Some(&Dialog::Password));
        assert!(app.account.sessions.action.busy());
        let _ = app.update(Event::Finished(current, "完成", Err("密码错误".into())).into());
        assert_eq!(app.dialog(), Some(&Dialog::Password));
        assert_eq!(app.account.password.error, "密码错误");
        assert_eq!(app.account.sessions.status, "密码错误");
        let current = app.begin_session_action();
        let _ = app.update(Event::Finished(current, "完成", Ok(())).into());
        assert_eq!(app.dialog(), Some(&Dialog::Sessions));
        assert_eq!(app.account.sessions.status, "完成");
    }

    #[test]
    fn late_results_of_a_closed_dialog_are_ignored() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let _ = app.update(Action::Show(Dialog::Sessions));
        let stale = app.account.turn;
        let _ = app.update(Action::Close);
        let _ = app.update(Action::Show(Dialog::Sessions));
        let reply = json!({"sessions":[{"id":1,"current":true},{"id":2}]});
        let _ = app.update(Event::Loaded(stale, Ok(reply.clone())).into());
        assert!(app.account.sessions.list.is_empty());
        let turn = app.account.turn;
        let _ = app.update(Event::Loaded(turn, Ok(reply)).into());
        assert_eq!(app.session_rows(), ["session:1", "session:2"]);
        let _ = app.update(Event::AskRevoke(1).into());
        assert_eq!(app.dialog(), Some(&Dialog::Sessions));
        let _ = app.update(Event::AskRevoke(2).into());
        assert!(matches!(app.dialog(), Some(Dialog::Confirm(_))));
        let _ = app.account_event(&chat_client::Event::Offline);
        assert!(app.in_chat());
    }
}
