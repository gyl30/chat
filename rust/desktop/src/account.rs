//! 登录、注册、设置和账号安全的弹窗。每个弹窗的内容只放在它自己的状态里。
mod blocked;
mod bots;
mod closing;
mod deletion;
mod editor;
mod login;
mod password;
mod profile;
mod registration;
mod sessions;
mod settings;

use super::*;
use crate::kit::{Entry, Input, Kit, Line, Look, Popup, Press, Size, Spot, icon, press};
use crate::panels::people::Rows;
use crate::view::{Ui, date, margins, rgb};
use iced::{
    Center, Fill,
    widget::{
        Column, column, container, row, space, stack,
        text::{LineHeight, Text},
    },
};
/// 编辑资料弹窗的默认按钮。
pub(crate) const SAVE_PROFILE: AccountAction = AccountAction::Editor(editor::Event::Save);

pub(crate) use login::{TOGGLE_SERVER, first_focus};

type Answer = Result<Value, String>;

/// Qt 默认样式下表单弹窗的留白和间距，不受主题影响。留白包含弹窗的边框。
const MARGIN: f32 = 9.;
const SPACING: f32 = 6.;
/// 登录和注册页下方的链接在 common.qss 中高 28px，上下各有 2px 边框。
const AUTH_LINK_HEIGHT: f32 = 32.;

/// 注册与返回登录使用登录页的强调色，区别于正文里的普通链接。
fn auth_link(kit: Kit, label: &'static str) -> Press<'static> {
    use crate::kit::Status;
    kit.button(label, Look::Link)
        .height(AUTH_LINK_HEIGHT)
        .paint(move |status, focused| {
            let mut face = kit.face(Look::Link, status, focused);
            let colors = kit.colors();
            face.border.width = 2.;
            face.text = Some(rgb(match status {
                Status::Disabled => colors.text_muted,
                Status::Pressed => colors.text,
                _ => colors.accent,
            }));
            if status == Status::Hovered {
                face.background = Some(rgb(colors.subtle).into());
            }
            face
        })
}

#[derive(Default)]
pub struct Account {
    pub server: String,
    pub username: String,
    pub server_options: bool,
    login: login::Form,
    registration: registration::Form,
    page: settings::Page,
    /// 自己的资料页上修改头像的进度或错误。
    avatar_status: String,
    editor: editor::Form,
    sessions: sessions::Sessions,
    password: password::Form,
    deletion: deletion::Form,
    blocked: blocked::Blocked,
    bots: bots::Bots,
    /// 正在写入本地发件箱的文字消息数。
    pub saving: usize,
    turn: u64,
}

/// 弹窗里的一次提交。重新打开弹窗后，之前的结果不再使用。
#[derive(Default)]
struct Attempt(Option<u64>);

impl Attempt {
    fn busy(&self) -> bool {
        self.0.is_some()
    }

    fn finish(&mut self, turn: u64) -> bool {
        let current = self.0 == Some(turn);
        if current {
            self.0 = None;
        }
        current
    }
}

#[derive(Clone, Debug)]
pub enum AccountAction {
    Login(login::Event),
    Registration(registration::Event),
    Page(settings::Page),
    Profile(profile::Event),
    Editor(editor::Event),
    Sessions(sessions::Event),
    Password(password::Event),
    Deletion(deletion::Event),
    Blocked(blocked::Event),
    Bots(bots::Event),
    Closing(closing::Event),
}

impl From<AccountAction> for Action {
    fn from(action: AccountAction) -> Self {
        Self::Account(action)
    }
}

impl Account {
    fn begin(&mut self) -> u64 {
        self.turn += 1;
        self.turn
    }

    /// 弹窗关闭后不保留其中的密码和密钥。
    pub fn forget_secrets(&mut self, open: &[Dialog]) {
        if !open.contains(&Dialog::Password) {
            self.password = password::Form::default();
        }
        if !open.contains(&Dialog::DeleteAccount) {
            self.deletion = deletion::Form::default();
        }
        if !open.contains(&Dialog::Bots) {
            self.bots = bots::Bots::default();
        }
        if !open.contains(&Dialog::Registration) && !self.registration.busy() {
            self.registration = registration::Form::default();
        }
    }
}

impl App {
    pub(crate) fn open_account(&mut self, dialog: &Dialog) -> Task<Action> {
        match dialog {
            Dialog::Registration => return self.open_registration(),
            Dialog::Settings => self.account.page = settings::Page::Home,
            Dialog::Profile => self.account.avatar_status.clear(),
            Dialog::EditProfile => return self.open_editor(),
            Dialog::Sessions => return self.open_sessions(),
            Dialog::Password => return self.open_password(),
            Dialog::DeleteAccount => return self.open_deletion(),
            Dialog::Blocked => return self.open_blocked(),
            Dialog::Bots => return self.open_bots(),
            _ => {}
        }
        Task::none()
    }

    pub(crate) fn account_view(&self, dialog: &Dialog) -> Option<Ui<'_>> {
        Some(match dialog {
            Dialog::Registration => self.registration_view(),
            Dialog::Settings => self.settings_view(),
            Dialog::EditProfile => self.editor_view(),
            Dialog::Sessions => self.sessions_view(),
            Dialog::Password => self.password_view(),
            Dialog::DeleteAccount => self.deletion_view(),
            Dialog::Blocked => self.blocked_view(),
            Dialog::Bots => self.bots_view(),
            _ => return None,
        })
    }

    pub(crate) fn account_update(&mut self, action: AccountAction) -> Task<Action> {
        match action {
            AccountAction::Login(event) => self.login_update(event),
            AccountAction::Registration(event) => self.registration_update(event),
            AccountAction::Page(page) => self.show_settings_page(page),
            AccountAction::Profile(event) => self.own_update(event),
            AccountAction::Editor(event) => self.editor_update(event),
            AccountAction::Sessions(event) => self.sessions_update(event),
            AccountAction::Password(event) => self.password_update(event),
            AccountAction::Deletion(event) => self.deletion_update(event),
            AccountAction::Blocked(event) => self.blocked_update(event),
            AccountAction::Bots(event) => self.bots_update(event),
            AccountAction::Closing(event) => self.closing_update(event),
        }
    }

    /// 服务器通知和连接变化对打开着的弹窗的影响。
    pub(crate) fn account_event(&mut self, event: &Event) -> Task<Action> {
        match event {
            Event::Offline => {
                for dialog in [Dialog::Sessions, Dialog::Bots] {
                    self.close_from(&dialog);
                }
            }
            Event::Queued(_) | Event::QueueFailed(..) => {
                self.account.saving = self.account.saving.saturating_sub(1);
            }
            Event::Notification(method, _)
                if method == "login_sessions_changed"
                    && self.dialogs.contains(&Dialog::Sessions) =>
            {
                return self.load_sessions();
            }
            Event::Notification(method, params)
                if method == "profile_changed" && params["user"] == self.user =>
            {
                self.call("get_user_profile", json!({"user":self.user}));
            }
            Event::Online(user) => self.call("get_user_profile", json!({"user":user})),
            Event::Reply {
                method: "clear_avatar",
                params,
                ..
            } if params["conversation"].is_null() => self.account.avatar_status.clear(),
            _ => {}
        }
        Task::none()
    }

    /// 没有搜索框的列表弹窗中可以用方向键移动的行。
    pub(crate) fn account_rows(&self) -> Option<Rows> {
        let (scroll, ids) = match self.dialog()? {
            Dialog::Sessions => (sessions::LIST, self.session_rows()),
            Dialog::Blocked => (blocked::LIST, self.blocked_rows()),
            Dialog::Bots => (bots::LIST, self.account.bots.rows()),
            _ => return None,
        };
        Some(Rows {
            scroll,
            search: "",
            ids,
        })
    }
}

/// 表单弹窗：上面是内容，底部是右对齐的标准按钮，宽度由内容决定。
fn form_dialog<'a>(
    kit: Kit,
    title: &'a str,
    width: f32,
    content: Column<'a, Action>,
    buttons: [Press<'a>; 2],
) -> Ui<'a> {
    let [accept, cancel] = buttons;
    let buttons = row![space::horizontal(), accept, cancel].spacing(SPACING);
    let body = content.push(buttons).spacing(SPACING).padding(MARGIN);
    kit.dialog_box(
        column![kit.dialog_title(title, None), body],
        width + 2. * MARGIN,
        iced::Shrink,
    )
}

/// Qt 标准按钮栏里的按钮，比普通按钮宽。
fn form_button<'a>(kit: Kit, label: &'a str, look: Look, action: Option<Action>) -> Press<'a> {
    kit.box_button(label, look).on_press_maybe(action)
}

/// 密码输入框，提交期间不能修改。
fn secret<'a>(
    kit: Kit,
    id: &'static str,
    value: &str,
    enabled: bool,
    change: fn(String) -> AccountAction,
) -> Input<'a> {
    let field = kit.masked(kit.input("", value), value);
    field
        .id(id)
        .with(|field| field.on_input_maybe(enabled.then_some(move |value| change(value).into())))
}

/// 左边是说明、右边是输入框的一行。
fn labelled<'a>(kit: Kit, label: &'a str, width: f32, field: Input<'a>) -> Ui<'a> {
    row![container(kit.text(label, Size::Body)).width(width), field]
        .spacing(SPACING)
        .align_y(Center)
        .into()
}

/// Qt 的文字标签每行向上取整，比单行控件里的文字高。
fn passage<'a>(kit: Kit, text: &'a str, size: Size) -> Text<'a> {
    let line = Kit::wrapped_line(kit.px(size));
    kit.text(text, size)
        .line_height(LineHeight::Absolute(line.into()))
}

/// 表单里的错误说明，没有时不占位置。
fn problem<'a>(kit: Kit, text: &'a str) -> Option<Ui<'a>> {
    (!text.is_empty()).then(|| kit.tinted(text, Size::Meta, kit.colors().danger).into())
}
