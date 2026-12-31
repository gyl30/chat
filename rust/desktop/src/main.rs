mod appearance;
mod batches;
mod capture;
mod channels;
mod chat;
mod composer;
mod emoji;
mod files;
mod frame;
mod icons;
#[allow(dead_code, unused_imports)]
mod kit;
mod links;
mod login;
mod media;
mod panels;
mod poll;
mod preferences;
mod reading;
mod records;
mod selection;
mod sidebar;
mod timeline;
mod updates;
mod view;

use chat::Menu;
use chat_client::channel::Access;
use chat_client::{Client, Command, Draft, Event, Login, Pending};
use chat_ui_media::scale::UiScale;
use iced::{Element, Subscription, Task, Theme, keyboard, widget::operation};
use icons::Icon;
use kit::{Confirm, Prompt};
use serde_json::{Value, json};
use sidebar::SidebarMenu;
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

fn main() -> iced::Result {
    appearance::allow_upright_italics();
    iced::daemon(App::boot, App::update, App::window_view)
        .title("Chat")
        .default_font(appearance::default_font())
        .theme(|app: &App, _| app.theme())
        .scale_factor(|_, _| UiScale::factor())
        .subscription(App::subscription)
        .run()
}

/// 叠在工作区上面的弹窗，后打开的在上面。
#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    Settings,
    Profile,
    Sessions,
    Password,
    Blocked,
    Registration,
    Friends,
    AddFriend,
    User(i64),
    Groups,
    CreateGroup,
    JoinGroup,
    JoinRequests,
    Room(i64),
    Channels,
    Readers(i64),
    EditMessage(i64),
    Preview,
    Search,
    Shared(i64),
    Bookmarks,
    Forward(Vec<i64>),
    Bundle,
    Poll,
    Voters,
    Link(String),
    Confirm(Confirm),
    Prompt(Prompt),
}

/// 贴着按钮弹出的面板。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Panel {
    Emoji(emoji::Tab),
}

/// 与服务器的连接进度，聊天标题下方的提示据此显示。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Connection {
    #[default]
    Online,
    Connecting,
    Restoring,
    Waiting {
        seconds: u64,
    },
    /// 刚刚恢复，短暂显示后回到 Online。
    Restored,
}

#[derive(Clone, Copy, Debug)]
enum Field {
    Server,
    Username,
    Password,
    ConfirmPassword,
    Filter,
    Search,
    StartDate,
    EndDate,
    Title,
    Notice,
    About,
    Nickname,
    Signature,
    CurrentPassword,
    NewPassword,
    RepeatPassword,
    Question,
    Explanation,
    PollOption(usize),
    Token,
    Folder,
    Edit,
    Caption,
    ChannelQuery,
    ChannelTitle,
    KeyName,
}

#[derive(Clone, Debug)]
enum Action {
    Input(Field, String),
    Quick(sidebar::QuickAction),
    DragRoom(i64),
    DropRoom {
        target: Option<i64>,
        folder: i64,
    },
    CancelDrag,
    Connect,
    ChangePassword,
    EditLast,
    SaveEdit(i64, Option<chat_client::MessageRevision>),
    ContinueEdit,
    ToggleRegistration,
    SelectAccount(String),
    Frame(frame::Control),
    WindowResized(iced::Size),
    Maximized(bool),
    ServerOptions,
    Events(Vec<Event>),
    Appearance(appearance::Preference),
    Background(chat_theme::Background),
    Scale(UiScale),
    ControlEnter(bool),
    ReduceMotion(bool),
    SystemTheme(iced::theme::Mode),
    Media(media::MediaAction),
    People(panels::people::PeopleAction),
    Logout,
    /// 不等倒计时，立即重连。
    Reconnect,
    Show(Dialog),
    /// 关闭最上层弹窗。
    Close,
    Popup(kit::PopupEvent),
    PopupKey(kit::Key),
    Panel(kit::PanelEvent),
    Toast(kit::ToastEvent),
    Ask(Confirm),
    /// 确认框中的操作按钮：先关闭确认框，再执行。
    Accept,
    EditPrompt(String),
    SubmitPrompt,
    Browse(bool),
    CreateChannel,
    ManageKeys(i64),
    CopyPublishKey,
    ToggleCreate,
    Open(i64, Option<i64>),
    Unpin {
        room: i64,
        message: i64,
    },
    Call(&'static str, Value),
    Confirm(&'static str, &'static str, Value),
    Compose(String),
    InsertEmoji(&'static str),
    StartMention,
    Mention(String),
    Edit(iced::widget::text_editor::Action),
    Format,
    MentionAll,
    Reply(i64),
    Select(i64),
    DoubleClick(i64),
    Context(i64),
    Menu(Menu),
    Sidebar(SidebarMenu),
    ToggleFolder(i64),
    RoomContext(i64),
    MuteFor(i64, u8),
    Adjacent(bool),
    MentionEveryone,
    ToggleSelection(i64),
    Scrolled,
    Modifiers(keyboard::Modifiers),
    CopySelection,
    NextHit(bool),
    Detail,
    LocateHit,
    Measured(reading::Metrics),
    JumpBack,
    FlashEnded(i64),
    Latest,
    Page(bool),
    PollMode(poll::Mode),
    PollNamed,
    Correct(usize),
    RemoveOption(usize),
    SwapOptions(usize, usize),
    DragOption(usize),
    MoveOption(usize),
    Send,
    Files(files::FileAction),
    StartCapture,
    Capture(capture::CaptureAction),
    Post(Value),
    Record(records::RecordAction),
    Retry(i64),
    Remove(i64),
    ToggleMember(i64),
    Copy(String),
    Excerpt(iced::widget::text_editor::Action),
    Link(String),
    Visit,
    Visited(bool),
    Search(bool),
    Refine(panels::search::Filter),
    Focus(bool),
    Tab(bool),
    Tick,
    FlushDraft,
    Escape,
}

#[derive(Default)]
struct Account {
    server_options: bool,
    server: String,
    username: String,
    password: String,
    recent: Vec<String>,
    registration: Option<login::Registration>,
}

#[derive(Default)]
struct Directory {
    contacts: Value,
    requests: Value,
    presence: chat_client::Presence,
    conversations: Vec<Value>,
    permissions_synced: bool,
    folders: Vec<Value>,
    members: Vec<Value>,
    members_room: i64,
    join_requests: Vec<Value>,
    blocks: Vec<Value>,
    devices: Vec<Value>,
    invite: String,
}

#[derive(Default)]
struct Timeline {
    id: i64,
    messages: Vec<Value>,
    excerpt: iced::widget::text_editor::Content,
    markdown: HashMap<i64, Vec<iced::widget::markdown::Item>>,
    selection: BTreeSet<i64>,
    selection_base: i64,
    votes: HashMap<i64, i64>,
    first_unread: Option<i64>,
    scrolled_up: bool,
    /// 列表下方未显示的高度，以及列表自身的高度。
    below: f32,
    height: f32,
    /// 刚定位到的消息，短暂高亮。
    flash: i64,
    /// 标题栏下方的说明，例如消息要等连接恢复后才发送。
    status: String,
    offset: f32,
    loading: bool,
    /// 首页还没有返回，先显示上次离开时的内容。
    opening: bool,
    last_read: i64,
    top: Option<reading::Position>,
    restore: Option<reading::Position>,
    back: Vec<reading::Position>,
    has_more: bool,
    has_newer: bool,
    anchor: Option<i64>,
    selected: i64,
    menu: Menu,
    bookmark: chat::Bookmark,
    receipts: chat_client::Receipts,
    typing: chat_client::Typing,
    edit: chat::EditDraft,
}

#[derive(Default)]
struct Form {
    filter: String,
    search: String,
    title: String,
    token: String,
    folder: String,
    notice: String,
    about: String,
    nickname: String,
    signature: String,
    current_password: String,
    new_password: String,
    repeat_password: String,
    poll: poll::PollForm,
    members: BTreeSet<i64>,
}

#[derive(Default)]
struct App {
    desktop: chat_ui_media::desktop::Desktop,
    /// 聊天窗口。截图时另有覆盖各屏幕的窗口。
    main_window: Option<iced::window::Id>,
    maximized: bool,
    capture: capture::Capture,
    appearance: appearance::Preference,
    background: chat_theme::Background,
    wallpaper: chat_theme::Wallpaper<iced::widget::image::Handle>,
    next_scale: UiScale,
    control_enter: bool,
    reduce_motion: bool,
    recent_emoji: emoji::Recent,
    system_theme: iced::theme::Mode,
    media: media::Media,
    account: Account,
    client: Option<Client>,
    files: files::Files,
    user: i64,
    connected: bool,
    connection: Connection,
    focused: bool,
    modifiers: keyboard::Modifiers,
    window: iced::Size,
    dialogs: Vec<Dialog>,
    shade: kit::Fade,
    zoom: kit::Fade,
    popup: Option<kit::Popup>,
    floating: Option<kit::Floating>,
    toast: kit::Toast,
    sidebar_menu: SidebarMenu,
    quick: sidebar::QuickSearch,
    quick_scope: Option<i64>,
    drag_room: Option<i64>,
    collapsed_folders: BTreeSet<i64>,
    /// 登录页上的状态文字。
    status: String,
    data: Directory,
    channels: channels::Channels,
    people: panels::people::People,
    form: Form,
    timeline: Timeline,
    page_changes: chat_client::PageChanges,
    positions: HashMap<i64, reading::Position>,
    recent: chat_client::Recent<Timeline>,
    drafts: HashMap<i64, Draft>,
    editor: iced::widget::text_editor::Content,
    pending: Vec<Pending>,
    unsaved: BTreeSet<i64>,
    hits: Vec<Value>,
    voters: poll::Voters,
    records: records::Records,
    pending_bookmark_queries: usize,
    bookmarks: Vec<Value>,
    bundle: Vec<Value>,
    bundle_id: i64,
    next_search: Option<i64>,
    next_bookmark: Option<i64>,
    search: panels::search::Search,
    next_bundle: Option<Value>,
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn number(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}
fn name(v: &Value) -> &str {
    ["remark", "nickname", "username"]
        .into_iter()
        .map(|k| string(&v[k]))
        .find(|s| !s.is_empty())
        .unwrap_or("用户")
}
fn find(values: &[Value], id: i64) -> &Value {
    values
        .iter()
        .find(|v| v["id"] == id)
        .unwrap_or(&Value::Null)
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl App {
    fn boot() -> (Self, Task<Action>) {
        let (main_window, opened) = iced::window::open(frame::settings());
        let mut app = Self {
            main_window: Some(main_window),
            focused: true,
            window: frame::login_size(),
            appearance: appearance::Preference::load(),
            background: preferences::load("background.json").unwrap_or_default(),
            recent_emoji: emoji::Recent::load(),
            next_scale: UiScale::load(),
            control_enter: preferences::load("control_enter.json").unwrap_or_default(),
            reduce_motion: preferences::load("reduce_motion.json").unwrap_or_default(),
            ..Self::default()
        };
        app.account = Account::restore(std::env::args().nth(1));
        let focus = if app.account.username.is_empty() {
            "username"
        } else {
            "password"
        };
        (
            app,
            Task::batch([
                iced::system::theme().map(Action::SystemTheme),
                opened.then(move |_| operation::focus(focus)),
            ]),
        )
    }

    fn subscription(&self) -> Subscription<Action> {
        let events = iced::event::listen_with(|event, status, window| {
            use keyboard::key::Named;
            let action = match event {
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                    iced::mouse::Button::Left,
                ))
                | iced::Event::Touch(
                    iced::touch::Event::FingerLifted { .. } | iced::touch::Event::FingerLost { .. },
                ) => Some(Action::CancelDrag),
                iced::Event::Window(iced::window::Event::CloseRequested) => {
                    Some(Action::Frame(frame::Control::Close))
                }
                iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                    Some(Action::Files(files::FileAction::Drop(path)))
                }
                iced::Event::Window(iced::window::Event::Resized(size)) => {
                    Some(Action::WindowResized(size))
                }
                iced::Event::Window(iced::window::Event::Focused) => Some(Action::Focus(true)),
                iced::Event::Window(iced::window::Event::Unfocused) => Some(Action::Focus(false)),
                iced::Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                    Some(Action::Modifiers(modifiers))
                }
                iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                    let adjacent = sidebar::shortcut(&key, modifiers).map(Action::Adjacent);
                    match key.as_ref() {
                        _ if adjacent.is_some() => adjacent,
                        keyboard::Key::Named(Named::F10) if modifiers.shift() => {
                            Some(Action::Menu(Menu::Message))
                        }
                        keyboard::Key::Named(direction @ (Named::ArrowUp | Named::ArrowDown))
                            if modifiers.is_empty() =>
                        {
                            Some(Action::Quick(sidebar::QuickAction::Arrow(
                                direction == Named::ArrowUp,
                            )))
                        }
                        keyboard::Key::Named(Named::F3) => Some(Action::NextHit(modifiers.shift())),
                        keyboard::Key::Named(Named::Enter)
                            if status == iced::event::Status::Ignored =>
                        {
                            Some(Action::Detail)
                        }
                        keyboard::Key::Character("c") if modifiers.command() => {
                            Some(Action::CopySelection)
                        }
                        keyboard::Key::Named(Named::PageUp) => Some(Action::Page(false)),
                        keyboard::Key::Named(Named::PageDown) => Some(Action::Page(true)),
                        keyboard::Key::Named(Named::End)
                            if status == iced::event::Status::Ignored || modifiers.command() =>
                        {
                            Some(Action::Latest)
                        }
                        keyboard::Key::Named(Named::Escape) if modifiers.is_empty() => {
                            Some(Action::Escape)
                        }
                        keyboard::Key::Named(Named::Tab)
                            if status == iced::event::Status::Ignored =>
                        {
                            Some(Action::Tab(modifiers.shift()))
                        }
                        keyboard::Key::Character("a") if modifiers.control() && modifiers.alt() => {
                            Some(Action::StartCapture)
                        }
                        keyboard::Key::Character("v")
                            if modifiers.command() && status == iced::event::Status::Ignored =>
                        {
                            Some(Action::Files(files::FileAction::Paste(true)))
                        }
                        keyboard::Key::Character("f") if modifiers.command() => {
                            Some(Action::Search(!modifiers.shift()))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            action.map(|action| (window, action))
        })
        .with(self.main_window)
        .filter_map(|(main, (window, action))| (main == Some(window)).then_some(action));
        let events = Subscription::batch([
            events,
            iced::system::theme_changes().map(Action::SystemTheme),
            self.timeline.flash_timer(),
            self.mute_expiry(),
            self.toast_expiry(),
        ]);
        let events = if self.unsaved.is_empty() {
            events
        } else {
            Subscription::batch([
                events,
                iced::time::every(std::time::Duration::from_millis(140))
                    .map(|_| Action::FlushDraft),
            ])
        };
        if self.user != 0
            || self.timeline.typing.is_active()
            || self.media.recording()
            || self.files.downloads.running()
        {
            Subscription::batch([
                events,
                iced::time::every(std::time::Duration::from_millis(500)).map(|_| Action::Tick),
            ])
        } else {
            events
        }
    }

    fn submit(&mut self, cmd: Command) -> bool {
        if let Some(c) = &self.client {
            let page = match &cmd {
                Command::Call("get_messages", params) => params["conversation"].as_i64(),
                _ => None,
            };
            match c.submit(cmd) {
                Ok(()) => {
                    if let Some(room) = page {
                        self.page_changes.begin(room);
                    }
                    return true;
                }
                Err(e) => self.fail(e),
            }
        }
        false
    }

    fn call(&mut self, method: &'static str, params: Value) {
        self.submit(Command::Call(method, params));
    }

    /// 发送请求并把它自己的结果交给 `then`，用于需要区分是哪次操作的弹窗。
    fn request(
        &mut self,
        method: &'static str,
        params: Value,
        then: impl FnOnce(Result<Value, String>) -> Action + Send + 'static,
    ) -> Task<Action> {
        let (reply, result) = tokio::sync::oneshot::channel();
        if !self.submit(Command::Request(method, params, reply)) {
            return Task::none();
        }
        Task::perform(result, move |result| {
            then(result.unwrap_or_else(|_| Err("连接已断开".into())))
        })
    }

    fn conversation(&self) -> &Value {
        find(&self.data.conversations, self.timeline.id)
    }

    fn update(&mut self, action: Action) -> Task<Action> {
        let in_chat = self.in_chat();
        let paused = in_chat && !self.can_read();
        let login = self.user == 0;
        let depth = self.dialogs.len();
        let editing = self.timeline.menu == Menu::Edit;
        let task = self.handle(action);
        let task = if self.dialogs.len() > depth {
            kit::unfocus().chain(task)
        } else {
            task
        };
        self.media
            .reshape_avatars(self.skin().metrics.radius.avatar_percent);
        if !self.dialogs.contains(&Dialog::Channels) {
            self.channels.keys = Default::default();
        }
        if editing && self.timeline.menu != Menu::Edit {
            self.timeline.edit = chat::EditDraft::default();
        }
        if !self.dialogs.contains(&Dialog::Settings) {
            self.form.clear_passwords();
        }
        if in_chat && !self.in_chat() {
            self.stop_typing();
        }
        if login != (self.user == 0) {
            return Task::batch([task, self.switch_page(), self.window_action()]);
        }
        if paused && self.can_read() && !self.timeline.messages.is_empty() {
            return Task::batch([task, self.timeline.measure(None, false)]);
        }
        task
    }

    fn handle(&mut self, action: Action) -> Task<Action> {
        let id = self.timeline.id;
        if !self.permits(&action) {
            return Task::none();
        }
        if self.capture.active()
            && matches!(
                action,
                Action::Files(_)
                    | Action::StartCapture
                    | Action::Search(_)
                    | Action::Page(_)
                    | Action::Latest
                    | Action::CopySelection
                    | Action::NextHit(_)
                    | Action::Detail
            )
        {
            return Task::none();
        }
        if (self.popup.is_some() || self.floating.is_some())
            && matches!(
                action,
                Action::Quick(sidebar::QuickAction::Arrow(_))
                    | Action::Adjacent(_)
                    | Action::Tab(_)
                    | Action::Page(_)
                    | Action::Latest
                    | Action::NextHit(_)
                    | Action::Detail
            )
        {
            return Task::none();
        }
        if self.sidebar_menu != SidebarMenu::Closed {
            match action {
                Action::Escape => {
                    self.sidebar_menu = SidebarMenu::Closed;
                    return Task::none();
                }
                Action::Show(_)
                | Action::Open(..)
                | Action::Search(_)
                | Action::Call(..)
                | Action::MuteFor(..)
                | Action::Focus(false)
                | Action::Logout => self.sidebar_menu = SidebarMenu::Closed,
                Action::Edit(_)
                | Action::EditLast
                | Action::Input(..)
                | Action::Send
                | Action::StartCapture
                | Action::Tab(_)
                | Action::Page(_)
                | Action::Latest
                | Action::NextHit(_)
                | Action::CopySelection
                | Action::Menu(_)
                | Action::Detail
                | Action::Files(files::FileAction::Paste(_)) => {
                    return Task::none();
                }
                _ => {}
            }
        }
        self.timeline.menu.dismiss_on(&action);
        match action {
            Action::Frame(frame::Control::Close) if self.desktop.hide_on_close() => {
                return self
                    .with_window(|id| iced::window::set_mode(id, iced::window::Mode::Hidden));
            }
            Action::Frame(control) => return self.with_window(|id| control.perform(id)),
            Action::WindowResized(size) => {
                self.window = size;
                self.popup = None;
                self.floating = None;
                return self
                    .with_window(|id| iced::window::is_maximized(id).map(Action::Maximized));
            }
            Action::Maximized(maximized) => self.maximized = maximized,
            Action::ServerOptions => {
                self.account.server_options = !self.account.server_options;
                return operation::focus(if self.account.server_options {
                    "server"
                } else {
                    "username"
                });
            }
            Action::Sidebar(menu) => {
                self.timeline.menu = Menu::Closed;
                self.sidebar_menu = menu;
                self.sync_sidebar_menu();
            }
            Action::DragRoom(id) => self.drag_room = Some(id),
            Action::DropRoom { target, folder } => return self.drop_room(target, folder),
            Action::CancelDrag => {
                self.drag_room = None;
                self.people.cancel_drag();
                self.form.poll.dragging = None;
            }
            Action::ToggleFolder(folder) => self.toggle_folder(folder),
            Action::RoomContext(room) => return sidebar::context_menu(room),
            Action::MuteFor(room, hours) => self.mute_for(room, hours),
            Action::Adjacent(previous) => {
                if self.can_read()
                    && (!self.files.staging() || self.files.pictures_only())
                    && !self.media.recording()
                    && let Some(next) = self.adjacent(previous)
                {
                    return self.open(next, None).chain(sidebar::reveal(next));
                }
            }
            Action::Menu(menu) => return self.toggle_menu(menu),
            Action::Context(mid) => {
                self.timeline.select_message(mid, true);
                if self.timeline.menu == Menu::Message && self.timeline.selected == mid {
                    self.query_bookmark();
                }
            }
            Action::Escape if self.user == 0 && self.account.registration.is_some() => {
                return self.toggle_registration();
            }
            Action::ToggleRegistration => return self.toggle_registration(),
            Action::SelectAccount(username) => return self.select_account(username),
            Action::Connect if self.client.is_none() => return self.connect(),
            Action::Connect => {}
            Action::ChangePassword => self.change_password(),
            Action::Input(_, _) if self.user == 0 && self.client.is_some() => {}
            Action::Quick(sidebar::QuickAction::Arrow(up)) if self.moves_rows() => {
                return self.people_update(panels::people::PeopleAction::Arrow(up));
            }
            Action::Quick(action) => return self.quick_update(action),
            Action::People(action) => return self.people_update(action),
            Action::Input(field, value) => {
                self.input(field, value);
                if matches!(field, Field::Filter) {
                    return self.restart_quick();
                }
                if self.dialog() == Some(&Dialog::Search) {
                    self.search.current = None
                }
            }
            Action::Events(events) => {
                let scope = self.quick_scope;
                let mut refresh = false;
                let mut tasks = Vec::new();
                for event in events {
                    if let Event::Restored(user) | Event::Online(user) = &event
                        && self.user == 0
                    {
                        self.restore_folders(*user);
                    }
                    refresh |= self.quick.invalidated(self.quick_scope, &event);
                    tasks.push(self.media_event(&event));
                    let people = event.clone();
                    tasks.push(self.event(event));
                    tasks.push(self.people_event(&people));
                    self.sync_sidebar_menu();
                    self.sync_message_menu();
                    self.sync_ballots();
                    self.sync_voters();
                }
                if refresh || scope != self.quick_scope {
                    tasks.push(self.restart_quick());
                }
                return Task::batch(tasks);
            }
            Action::SystemTheme(mode) => self.system_theme = mode,
            Action::Scale(scale) => match scale.save() {
                Ok(()) => self.next_scale = scale,
                Err(error) => self.fail(format!("无法保存界面缩放：{error}")),
            },
            Action::ReduceMotion(enabled) => match preferences::save("reduce_motion.json", enabled)
            {
                Ok(()) => self.reduce_motion = enabled,
                Err(e) => self.fail(format!("无法保存动态效果偏好：{e}")),
            },
            Action::ControlEnter(enabled) => {
                self.control_enter = enabled;
                if let Err(e) = preferences::save("control_enter.json", enabled) {
                    self.fail(format!("无法保存发送快捷键：{e}"));
                }
            }
            Action::Background(background) => {
                match preferences::save("background.json", background) {
                    Ok(()) => self.background = background,
                    Err(e) => self.fail(format!("无法保存聊天背景：{e}")),
                }
            }
            Action::Appearance(preference) => {
                self.appearance = preference;
                if let Err(e) = preference.save() {
                    self.fail(format!("无法保存外观偏好：{e}"));
                }
            }
            Action::Media(action) => return self.media_update(action),
            Action::StartCapture if self.in_chat() && id > 0 && !self.media.recording() => {
                if self.files.busy() {
                    self.notify("文件传输完成后再截图")
                } else {
                    return self.start_capture();
                }
            }
            Action::StartCapture => {}
            Action::Capture(action) => return self.capture_update(action),
            Action::Files(action) => return self.files_update(action),
            Action::Logout => {
                self.stop_typing();
                self.submit(Command::Logout);
            }
            Action::Reconnect => {}
            Action::Tab(backwards) => {
                return self.move_focus(backwards);
            }
            Action::Focus(focused) => {
                self.focused = focused;
                if !focused {
                    self.floating = None;
                    self.form.poll.dragging = None;
                    self.drag_room = None;
                }
            }
            Action::FlushDraft => {
                for room in std::mem::take(&mut self.unsaved) {
                    if let Some(d) = self.drafts.get(&room).cloned()
                        && !self.submit(Command::Save(d))
                    {
                        self.unsaved.insert(room);
                    }
                }
            }
            Action::Tick => {
                self.files.downloads.poll();
                let now = Instant::now();
                self.timeline.typing.expire(now);
                let command = self.timeline.typing.idle(now);
                self.try_send_typing(command);
                return self.window_action();
            }
            Action::Show(dialog) => return self.show(dialog),
            Action::Close => return self.close_top(),
            Action::Popup(event) => return self.popup_update(event),
            Action::PopupKey(key) => return self.popup_key(key),
            Action::Panel(event) => self.panel_update(event),
            Action::Toast(event) => self.toast_update(event),
            Action::Ask(confirm) => self.push_dialog(Dialog::Confirm(confirm)),
            Action::Accept => {
                if let Some(Dialog::Confirm(confirm)) = self.dialog().cloned() {
                    self.pop_dialog();
                    return self.handle(*confirm.then);
                }
            }
            Action::EditPrompt(value) => {
                if let Some(Dialog::Prompt(prompt)) = self.dialogs.last_mut() {
                    prompt.value = value;
                }
            }
            Action::SubmitPrompt => {
                if let Some(Dialog::Prompt(prompt)) = self.dialog().cloned() {
                    self.pop_dialog();
                    return self.handle((prompt.then)(prompt.subject, prompt.value));
                }
            }
            Action::Browse(more) => self.browse_channels(more),
            Action::ToggleCreate => {
                self.channels.show_create = !self.channels.show_create;
                return operation::focus(if self.channels.show_create {
                    "channel-title"
                } else {
                    "channels"
                });
            }
            Action::ManageKeys(channel) => {
                self.channels.keys = Default::default();
                self.channels.keys.channel = channel;
                if channel > 0 {
                    self.call("list_publish_keys", json!({"conversation":channel}));
                }
            }
            Action::CopyPublishKey => {
                if let Some(secret) = self.channels.keys.secret.take() {
                    self.notify("发布密钥已复制，请妥善保存");
                    return iced::clipboard::write(secret);
                }
            }
            Action::CreateChannel => {
                let title = self.channels.title.trim();
                if title.is_empty() || title.len() > 256 {
                    self.fail("请输入频道名称，最多 256 字节")
                } else if !self.channels.creating {
                    self.channels.creating =
                        self.submit(Command::Call("create_channel", json!({"title":title})));
                }
            }
            Action::Open(conversation, around) => return self.open(conversation, around),
            Action::Confirm(label, method, params) => {
                let (text, verb) = self
                    .channel_confirmation(method, &params)
                    .unwrap_or_else(|| (format!("确认{label}？"), label));
                let then = Action::Call(method, params);
                self.push_dialog(Dialog::Confirm(Confirm::new(label, text, verb, then)));
            }
            Action::Escape => {
                if self.popup.take().is_some() || self.floating.take().is_some() {
                    return Task::none();
                }
                if self.drag_room.take().is_some() || self.form.poll.dragging.take().is_some() {
                    return Task::none();
                }
                if self.files.picture.take().is_some() {
                    return Task::none();
                }
                if self.capture.active() {
                    return self.capture_update(capture::CaptureAction::Cancel);
                }
                if self.timeline.menu == Menu::Edit && self.timeline.edit.confirm.take().is_some() {
                    return operation::focus("edit-message");
                }
                if self.timeline.menu != Menu::Closed {
                    self.timeline.menu = Menu::Closed;
                    return Task::none();
                }
                if self.dialog() == Some(&Dialog::Channels) && self.channels.show_create {
                    self.channels.show_create = false;
                    return operation::focus("channels");
                }
                if !self.in_chat() {
                    return self.close_top();
                }
                if !self.form.filter.is_empty() {
                    self.form.filter.clear();
                    return self.restart_quick();
                }
                if self.quick_scope.is_some() {
                    return self.quick_update(sidebar::QuickAction::ClearScope);
                }
                if self.files.staging() {
                    self.files.clear_staging();
                } else if !self.timeline.selection.is_empty() {
                    let _ = self.timeline.toggle(0, false);
                } else if self.timeline.selected != 0 {
                    self.timeline.selected = 0;
                } else if self.access(id).writable()
                    && self.drafts.get(&id).is_some_and(|d| d.reply_to > 0)
                {
                    self.change_draft(Action::Reply(0));
                } else if id > 0 {
                    self.remember();
                    self.close_timeline();
                    return operation::focus("quick-search");
                }
            }
            Action::Unpin { room, .. } => {
                self.call("unpin_group_message", json!({"conversation":room}))
            }
            Action::Record(action) => return self.record_update(action),
            Action::Call("get_poll_voters", params) => self.load_voters(params),
            Action::Call(method, params) => self.call(method, params),
            Action::MentionEveryone => return self.mention_everyone(),
            Action::InsertEmoji(value) => return self.insert_emoji(value),
            Action::StartMention => return self.start_mention(),
            Action::Mention(name) => return self.insert_mention(name),
            Action::EditLast => return self.edit_last_message(),
            Action::SaveEdit(id, revision) => self.save_edit(id, revision),
            Action::ContinueEdit => {
                self.timeline.edit.confirm = None;
                return operation::focus("edit-message");
            }
            Action::Edit(change) => self.edit(change),
            Action::Compose(_) | Action::Format | Action::MentionAll | Action::Reply(_) => {
                self.change_draft(action);
            }
            Action::Scrolled => return self.timeline.measure(None, true),
            Action::Measured(metrics) => return self.measured(metrics),
            Action::JumpBack => return self.navigate(),
            Action::FlashEnded(id) => {
                if self.timeline.flash == id {
                    self.timeline.flash = 0;
                }
            }
            Action::Latest if id > 0 && self.in_chat() => return self.show_latest(),
            Action::Page(down) if id > 0 && self.in_chat() => {
                let height = self.timeline.height;
                return operation::scroll_by(
                    "messages",
                    operation::AbsoluteOffset {
                        x: 0.,
                        y: if down { height } else { -height },
                    },
                )
                .chain(self.timeline.measure(None, true));
            }
            Action::Latest | Action::Page(_) => {}
            Action::Modifiers(modifiers) => self.modifiers = modifiers,
            Action::CopySelection if self.in_chat() && !self.timeline.selection.is_empty() => {
                return iced::clipboard::write(self.timeline.selected_text());
            }
            Action::CopySelection => {}
            Action::NextHit(reverse) if self.dialog() != Some(&Dialog::Search) => {
                return self.step_quick(reverse, true);
            }
            Action::NextHit(reverse) => return self.next_hit(reverse),
            Action::LocateHit => return self.locate_hit(),
            Action::Detail if self.in_chat() => self.open_record(self.timeline.selected),
            Action::Detail if self.dialog() == Some(&Dialog::Search) => return self.locate_hit(),
            Action::Detail => {}
            Action::ToggleSelection(mid) => {
                if let Err(reason) = self.timeline.toggle(mid, self.modifiers.shift()) {
                    self.fail(reason)
                }
            }
            Action::Select(mid) => self.timeline.select_message(mid, false),
            Action::DoubleClick(mid) => {
                let row = find(&self.timeline.messages, mid);
                if self.timeline.selection.is_empty()
                    && self.modifiers.is_empty()
                    && self.can_post_to(id)
                    && mid > 0
                    && row["deleted"] != true
                    && row["content"] == "message"
                    && !string(&row["attachment"]["media_type"]).starts_with("image/")
                {
                    self.change_draft(Action::Reply(mid));
                    return operation::focus("compose");
                }
                self.timeline.select_message(mid, false);
            }
            Action::PollMode(mode) => self.form.poll.mode = mode,
            Action::PollNamed => self.form.poll.named = !self.form.poll.named,
            Action::Correct(index) => self.form.poll.correct = Some(index),
            Action::RemoveOption(index) => self.form.poll.remove(index),
            Action::SwapOptions(a, b) => self.form.poll.swap(a, b),
            Action::DragOption(i) => self.form.poll.dragging = Some(i),
            Action::MoveOption(i) => self.form.poll.drag_to(i),
            Action::Send if self.files.defer_send(id, self.drafts.get(&id)) => {
                self.notify("正在处理粘贴内容或上传图片");
            }
            Action::Send if self.files.pictures_only() => {
                return self.files_update(files::FileAction::Confirm);
            }
            Action::Send => {
                if let Some(draft) = self.drafts.get(&id).cloned() {
                    self.send_draft(draft);
                }
            }
            Action::Post(value) => {
                if self.submit(Command::Send(value, None)) {
                    self.form.poll = Default::default();
                    self.close_dialogs();
                    self.timeline.selected = 0;
                    self.timeline.selection.clear();
                }
            }
            Action::Retry(mid) => {
                self.submit(Command::Retry(mid));
            }
            Action::Remove(mid) => {
                self.submit(Command::Remove(mid));
            }
            Action::ToggleMember(uid) => {
                if !self.form.members.remove(&uid) {
                    self.form.members.insert(uid);
                }
            }
            Action::Link(url) => self.review_link(url),
            Action::Visit => return self.visit_link(),
            Action::Visited(ok) => {
                if !ok {
                    self.fail("无法打开浏览器，可复制链接手动访问")
                }
            }
            Action::Excerpt(change) => {
                if self.timeline.menu == Menu::Excerpt && !change.is_edit() {
                    self.timeline.excerpt.perform(change);
                }
            }
            Action::Copy(value) => {
                self.notify("已复制");
                return iced::clipboard::write(value);
            }
            Action::Search(true) if self.user > 0 => {
                self.quick_scope = (id > 0).then_some(id);
                self.form.filter.clear();
                return Task::batch([self.restart_quick(), operation::focus("quick-search")]);
            }
            Action::Search(false) if self.user > 0 => {
                self.media.stop();
                self.form.search = self.form.filter.clone();
                self.call("message_search_scopes", json!({}));
                self.search = panels::search::Search::new(self.quick_scope);
                if let Some(scope) = self.quick_scope
                    && self.access(scope).has_members()
                {
                    self.call("get_members", json!({"conversation":scope}));
                }
                self.hits.clear();
                self.next_search = None;
                self.push_dialog(Dialog::Search);
                return operation::focus("search");
            }
            Action::Search(_) => {}
            Action::Refine(filter) => self.refine(filter),
        }
        Task::none()
    }

    fn input(&mut self, field: Field, value: String) {
        let target = match field {
            Field::Username => &mut self.account.username,
            Field::Password => &mut self.account.password,
            Field::ConfirmPassword => {
                let Some(form) = &mut self.account.registration else {
                    return;
                };
                &mut form.confirm
            }
            Field::Server => &mut self.account.server,
            Field::Filter => &mut self.form.filter,
            Field::Search => &mut self.form.search,
            Field::StartDate => &mut self.search.since,
            Field::EndDate => &mut self.search.until,
            Field::Title => &mut self.form.title,
            Field::Notice => &mut self.form.notice,
            Field::About => &mut self.form.about,
            Field::Nickname => &mut self.form.nickname,
            Field::Signature => &mut self.form.signature,
            Field::CurrentPassword => &mut self.form.current_password,
            Field::NewPassword => &mut self.form.new_password,
            Field::RepeatPassword => &mut self.form.repeat_password,
            Field::Question => &mut self.form.poll.question,
            Field::Explanation => &mut self.form.poll.explanation,
            Field::PollOption(i) => return self.form.poll.edit(i, value),
            Field::Token => &mut self.form.token,
            Field::Folder => &mut self.form.folder,
            Field::ChannelQuery => &mut self.channels.query,
            Field::KeyName => &mut self.channels.keys.name,
            Field::ChannelTitle => &mut self.channels.title,
            Field::Caption => &mut self.files.caption,
            Field::Edit => &mut self.timeline.edit.text,
        };
        *target = value;
    }

    fn change_draft(&mut self, action: Action) {
        let id = self.timeline.id;
        let d = self.drafts.entry(id).or_insert_with(|| Draft {
            conversation: id,
            ..Draft::default()
        });
        let text_changed = matches!(action, Action::Compose(_));
        match action {
            Action::Compose(text) if d.text != text => d.text = text,
            Action::Format => d.markdown = !d.markdown,
            Action::MentionAll => d.mention_all = !d.mention_all,
            Action::Reply(mid) => {
                d.reply_to = mid;
                self.timeline.selected = 0;
            }
            _ => return,
        }
        d.edited = now().max(d.edited.saturating_add(1));
        let nonempty = !d.text.is_empty();
        self.unsaved.insert(id);
        if text_changed && self.in_chat() && self.can_type() {
            let command = self.timeline.typing.edit(id, nonempty, Instant::now());
            self.try_send_typing(command);
        }
    }
}
