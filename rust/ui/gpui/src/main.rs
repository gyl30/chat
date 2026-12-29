use gpui::Focusable;
#[cfg(test)]
mod tests;
mod tray;
mod view;

use std::{sync::Arc, time::Duration};

use chat_ui_core::{
    Action, Chat, ToolKind,
    theme::{Preference, Theme},
};
use gpui::{
    App, Bounds, Context, Entity, KeystrokeEvent, Modifiers, QuitMode, ScrollHandle, Subscription,
    Task, Window, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_component::{
    Root,
    input::{InputEvent, InputState, TextareaState},
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Conversation,
    Channels,
    CreateChannel,
    ChannelSettings,
}

#[derive(Clone)]
enum Intent {
    Command(Action),
    Login,
    SelectAccount(String),
    PasswordEnter,
    ToggleRegistration,
    Send,
    Discover,
    Create,
    Navigate(Page),
    ToggleAccount,
}

#[derive(Default)]
struct DragPreview {
    points: Vec<[f32; 2]>,
    overlay: Option<Arc<gpui::RenderImage>>,
}

impl DragPreview {
    fn clear_image(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(image) = self.overlay.take() {
            cx.drop_image(image, Some(window));
        }
    }
}

enum ToolWidget {
    Input(Entity<InputState>),
    Text(Entity<TextareaState>),
    Image(
        Arc<gpui::RenderImage>,
        std::rc::Rc<std::cell::RefCell<DragPreview>>,
    ),
    None,
}

impl ToolWidget {
    fn image(data: &str) -> Self {
        match chat_ui_core::image_pixels(data).and_then(Self::texture) {
            Some(image) => Self::Image(image, Default::default()),
            None => Self::None,
        }
    }

    fn texture((w, h, mut pixels): (u32, u32, Vec<u8>)) -> Option<Arc<gpui::RenderImage>> {
        // GPUI 的 RenderImage 使用 BGRA 排列。
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let image = image::RgbaImage::from_raw(w, h, pixels)?;
        Some(Arc::new(gpui::RenderImage::new([image::Frame::new(image)])))
    }
}

struct Desktop {
    wallpaper: chat_ui_core::theme::Wallpaper<Arc<gpui::RenderImage>>,
    pictures: chat_ui_core::NativePictures<Arc<gpui::RenderImage>>,
    chat: Chat,
    preference: Preference,
    skin: &'static Theme,
    page: Page,
    account_open: bool,
    displayed_tail: Option<(i64, i64)>,
    anchor_revision: u32,
    server: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    confirmation: Entity<InputState>,
    login_username: Option<String>,
    draft: Entity<TextareaState>,
    room_filter: Entity<InputState>,
    query: Entity<InputState>,
    title: Entity<InputState>,
    tool_widgets: Vec<ToolWidget>,
    rooms: ScrollHandle,
    timeline: ScrollHandle,
    _shortcuts: Subscription,
    _poll: Task<()>,
}

impl Desktop {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let chat = Chat::new();
        tray::install(window, cx, chat.close_policy());
        let preference = Preference::load();
        let skin = view::theme(preference, window, cx);
        cx.observe_window_appearance(window, |this, window, cx| {
            this.skin = view::theme(this.preference, window, cx);
            cx.notify();
        })
        .detach();
        let server =
            cx.new(|cx| InputState::new(window, cx).default_value(chat.state().server.clone()));
        let username = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("请输入账号")
                .default_value(chat.state().username.clone())
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("恢复已有会话时可留空")
        });
        let confirmation = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("再次输入密码")
        });
        let draft = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .submit_on_enter(!chat.state().control_enter)
                .placeholder(chat.state().composer_hint())
        });
        let room_filter = cx.new(|cx| InputState::new(window, cx).placeholder("搜索"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("搜索公开频道"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("新频道名称"));

        for (input, intent) in [
            (&password, Intent::PasswordEnter),
            (&confirmation, Intent::Login),
            (&query, Intent::Discover),
            (&title, Intent::Create),
        ] {
            cx.subscribe_in(
                input,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if this.chat.state().tools.title.is_empty()
                        && matches!(event, InputEvent::PressEnter { .. })
                    {
                        this.handle(intent.clone(), window, cx);
                    }
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &room_filter,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if this.chat.state().tools.title.is_empty() && matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    this.chat.dispatch(Action::FilterRooms { query });
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &draft,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, shift } = event
                    && !shift
                    && (*secondary || !this.chat.state().control_enter)
                    && this.chat.state().tools.title.is_empty()
                {
                    this.handle(Intent::Send, window, cx);
                }
                if this.chat.state().tools.title.is_empty() && matches!(event, InputEvent::Change) {
                    let id = this.chat.state().active;
                    let text = input.read(cx).value().to_string();
                    this.chat.dispatch(Action::Edit { id, text });
                }
            },
        )
        .detach();
        username.update(cx, |input, cx| input.focus(window, cx));

        let owner = window.window_handle();
        let shortcut = cx.listener(move |this, event: &KeystrokeEvent, window, cx| {
            if window.window_handle() != owner
                || this.chat.state().user == 0
                || event
                    .context_stack
                    .iter()
                    .any(|ctx| ctx.contains("PopupMenu"))
            {
                return;
            }
            let key = &event.keystroke;
            let page = &this.chat.state().tools;
            if !page.title.is_empty() {
                let generation = page.generation;
                let action = match key.key.as_str() {
                    "escape" => Action::ToolBack { generation },
                    key_name if key.modifiers == Modifiers::control() && key_name.len() == 1 => {
                        let Some(index) = key_name.chars().next().and_then(|k| page.shortcut(k))
                        else {
                            return;
                        };
                        Action::ToolClick { generation, index }
                    }
                    _ => return,
                };
                cx.stop_propagation();
                this.update_chat(Some(action), window, cx);
                return;
            }
            if this.page != Page::Conversation {
                return;
            }
            if this.account_open {
                if key.key == "escape" {
                    this.account_open = false;
                    cx.stop_propagation();
                    cx.notify();
                }
                return;
            }
            if key.key == "c" && key.modifiers == Modifiers::secondary_key(cx) {
                let selection = gpui_base::TextSelection::selected_text(window, cx);
                if !selection.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(selection));
                    cx.stop_propagation();
                }
                return;
            }
            let search = |key: &str| Action::SearchKey { key: key.into() };
            let filter = this.room_filter.read(cx);
            let focused = filter.focus_handle(cx).is_focused(window);
            let draft = this.draft.read(cx);
            let editing = draft.focus_handle(cx).is_focused(window);
            if (focused && filter.is_composing()) || (editing && draft.is_composing()) {
                return;
            }
            let shortcut = match key.key.as_str() {
                "f" if key.modifiers == Modifiers::control() => {
                    this.room_filter.update(cx, |input, cx| {
                        input.set_value("", window, cx);
                        input.focus(window, cx);
                    });
                    Some(search("scope"))
                }
                "f" if key.modifiers == Modifiers::control() | Modifiers::shift() => {
                    Some(Action::Search)
                }
                "v" if key.modifiers == Modifiers::control() | Modifiers::shift() => {
                    Some(Action::PastePicture)
                }
                "a" if key.modifiers == Modifiers::control() | Modifiers::alt() => {
                    Some(Action::Capture)
                }
                "f3" if key.modifiers == Modifiers::default() => Some(search("next")),
                "f3" if key.modifiers == Modifiers::shift() => Some(search("previous")),
                "up" | "down" | "enter" if focused && key.modifiers == Modifiers::default() => {
                    Some(search(&key.key))
                }
                "up" if editing && key.modifiers == Modifiers::default() && draft.text() == "" => {
                    Some(Action::EditLast)
                }
                "escape"
                    if key.modifiers == Modifiers::default() && focused && filter.text() != "" =>
                {
                    this.room_filter
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    Some(Action::FilterRooms {
                        query: String::new(),
                    })
                }
                "escape" if key.modifiers == Modifiers::default() => Some(if focused {
                    search("escape")
                } else {
                    Action::Escape
                }),
                _ => None,
            };
            if let Some(action) = shortcut {
                cx.stop_propagation();
                this.update_chat(Some(action), window, cx);
                if key.key == "escape" && this.chat.state().active == 0 && !focused {
                    this.room_filter
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                return;
            }
            let previous = match key.key.as_str() {
                "tab" if key.modifiers == Modifiers::control() => false,
                "tab" if key.modifiers == Modifiers::control() | Modifiers::shift() => true,
                "up" | "down" if key.modifiers == Modifiers::alt() => key.key == "up",
                _ => return,
            };
            cx.stop_propagation();
            this.update_chat(Some(Action::Adjacent { previous }), window, cx);
        });
        let shortcuts = cx.intercept_keystrokes(shortcut);

        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(125))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| {
                        this.report_seen(window, cx);
                        this.update_chat(None, window, cx);
                        match this.chat.window_action() {
                            Some(chat_ui_core::WindowAction::Show(token)) => {
                                tray::restore(window, cx);
                                if let Some(token) = token {
                                    token.activate(window);
                                }
                            }
                            Some(chat_ui_core::WindowAction::Quit) => cx.quit(),
                            None => {}
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            wallpaper: Default::default(),
            pictures: Default::default(),
            chat,
            preference,
            skin,
            page: Page::Conversation,
            account_open: false,
            displayed_tail: None,
            anchor_revision: 0,
            server,
            username,
            password,
            confirmation,
            login_username: None,
            draft,
            room_filter,
            query,
            title,
            tool_widgets: Vec::new(),
            rooms: ScrollHandle::new(),
            timeline: ScrollHandle::new(),
            _shortcuts: shortcuts,
            _poll: poll,
        }
    }

    fn registering(&self) -> bool {
        self.login_username.is_some()
    }

    fn set_registration(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if enabled {
            self.login_username = Some(self.username.read(cx).value().to_string());
            self.username
                .update(cx, |input, cx| input.set_value("", window, cx));
        } else if let Some(name) = self.login_username.take() {
            self.username
                .update(cx, |input, cx| input.set_value(name, window, cx));
        }
        self.confirmation
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.password.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_placeholder(
                if enabled {
                    "请输入密码"
                } else {
                    "恢复已有会话时可留空"
                },
                window,
                cx,
            );
        });
    }

    fn handle(&mut self, intent: Intent, window: &mut Window, cx: &mut Context<Self>) {
        self.account_open = matches!(intent, Intent::ToggleAccount) && !self.account_open;
        let value = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let action = match intent {
            Intent::ToggleAccount => {
                cx.notify();
                return;
            }
            Intent::Command(action @ (Action::Emoji | Action::Mention)) => {
                let input = self.draft.read(cx);
                let selection = input.selected_range();
                action.at_bytes(&input.value(), selection.start, selection.end)
            }
            Intent::Command(action) => action,
            Intent::SelectAccount(name) => {
                if self.registering() || self.chat.state().connecting || self.chat.state().user != 0
                {
                    return;
                }
                self.username
                    .update(cx, |input, cx| input.set_value(name, window, cx));
                self.password.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
                Action::Dismiss
            }
            Intent::ToggleRegistration => {
                if self.chat.state().connecting || self.chat.state().user != 0 {
                    return;
                }
                self.set_registration(!self.registering(), window, cx);
                self.username
                    .update(cx, |input, cx| input.focus(window, cx));
                Action::Dismiss
            }
            Intent::PasswordEnter if self.registering() => {
                self.confirmation
                    .update(cx, |input, cx| input.focus(window, cx));
                return;
            }
            Intent::Login | Intent::PasswordEnter => {
                if self.chat.state().connecting || self.chat.state().user != 0 {
                    return;
                }
                Action::Login {
                    server: value(&self.server),
                    username: value(&self.username),
                    password: value(&self.password),
                    confirmation: self.registering().then(|| value(&self.confirmation)),
                }
            }
            Intent::Send => Action::Send {
                text: self.draft.read(cx).value().to_string(),
            },
            Intent::Discover => {
                self.page = Page::Channels;
                Action::Discover {
                    query: value(&self.query),
                }
            }
            Intent::Create => Action::Create {
                title: value(&self.title),
            },
            Intent::Navigate(page) => {
                self.page = page;
                cx.notify();
                return;
            }
        };
        self.update_chat(Some(action), window, cx);
    }

    fn at_bottom(&self) -> bool {
        self.timeline.max_offset().y + self.timeline.offset().y <= px(1.)
    }

    fn reset_tool_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.blur(cx);
        for widget in self.tool_widgets.drain(..) {
            if let ToolWidget::Image(image, drag) = widget {
                drag.borrow_mut().clear_image(window, cx);
                cx.drop_image(image, Some(window));
            }
        }
        let page = &self.chat.state().tools;
        if page.title.is_empty() {
            return;
        }
        let generation = page.generation;
        for (index, row) in page.rows.iter().enumerate() {
            if row.kind == ToolKind::Text {
                let field = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(5)
                        .default_value(row.detail.clone())
                });
                cx.subscribe_in(
                    &field,
                    window,
                    move |this, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            this.chat.dispatch(Action::ToolInput {
                                generation,
                                index: index as i32,
                                text: input.read(cx).value().to_string(),
                            });
                        }
                    },
                )
                .detach();
                self.tool_widgets.push(ToolWidget::Text(field));
                continue;
            }
            if !matches!(row.kind, ToolKind::Field | ToolKind::Secret) {
                self.tool_widgets
                    .push(if matches!(row.kind, ToolKind::Image | ToolKind::Canvas) {
                        ToolWidget::image(&row.detail)
                    } else {
                        ToolWidget::None
                    });
                continue;
            }
            let field = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(row.kind == ToolKind::Secret)
                    .default_value(row.detail.clone())
            });
            cx.subscribe_in(
                &field,
                window,
                move |this, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.chat.dispatch(Action::ToolInput {
                            generation,
                            index: index as i32,
                            text: input.read(cx).value().to_string(),
                        });
                    }
                },
            )
            .detach();
            self.tool_widgets.push(ToolWidget::Input(field));
        }
    }

    fn report_seen(&mut self, window: &Window, cx: &mut Context<Self>) {
        let state = self.chat.state();
        let Some(message) = state.messages.last().map(|m| m.id) else {
            return;
        };
        let id = state.active;
        if self.page != Page::Conversation
            || !state.tools.title.is_empty()
            || self.account_open
            || !window.is_visible()
            || !window.is_window_active()
            || self.displayed_tail != Some((id, message))
        {
            return;
        }
        let skip = usize::from(state.more_history);
        if self.anchor_revision != state.anchor_revision {
            self.anchor_revision = state.anchor_revision;
            if state.anchor_offset != 0
                && let Some(index) = state.messages.iter().position(|m| m.id == state.anchor)
                && let Some(bounds) = self.timeline.bounds_for_item(index + skip)
            {
                let mut offset = self.timeline.offset();
                offset.y =
                    self.timeline.bounds().top() - bounds.top() + px(state.anchor_offset as f32);
                self.timeline.set_offset(offset);
                cx.notify();
                return;
            }
        }
        let (first, offset) = self.timeline.logical_scroll_top();
        let top = state.messages[first.saturating_sub(skip).min(state.messages.len() - 1)].id;
        let (index, bottom) = self.timeline.logical_scroll_bottom();
        let last = index
            .checked_sub(usize::from(bottom > px(1.)))
            .filter(|i| *i >= first)
            .and_then(|i| i.checked_sub(skip))
            .and_then(|i| state.feed().nth(i))
            .map(|m| m.id);
        self.chat.dispatch(Action::Viewport {
            id,
            top,
            offset: if first < skip {
                0
            } else {
                f32::from(offset).round() as i32
            },
            bottom: self.at_bottom(),
        });
        if let Some(message) = last
            && self.timeline.bounds().size.height > px(0.)
        {
            self.chat.dispatch(Action::Seen { id, message });
        }
    }

    fn update_chat(&mut self, action: Option<Action>, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.chat.state();
        let tools = (before.tools.generation, before.tools.title.is_empty());
        let control_enter = before.control_enter;
        let selected = before.sidebar.iter().position(|room| room.selected);
        let (user, active) = (before.user, before.active);
        let revision = before.anchor_revision;
        let latest = before.feed().last().map(|m| m.id);
        let first = before.messages.first().map(|m| m.id);
        let clear = |input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        };
        if let Some(action) = action {
            let focus_draft = matches!(
                action,
                Action::Send { .. } | Action::QuickReply { .. } | Action::ReplyTo { .. }
            );
            let creating = matches!(action, Action::Create { .. });
            if matches!(
                action,
                Action::Open { .. }
                    | Action::Sidebar { .. }
                    | Action::DeleteChannel
                    | Action::Unsubscribe
            ) {
                self.page = Page::Conversation;
            }
            if self.chat.dispatch(action) {
                if focus_draft {
                    self.draft.update(cx, |input, cx| input.focus(window, cx));
                }
                if creating {
                    clear(&self.title, window, cx);
                }
            }
        } else if !self.chat.poll() {
            return;
        }

        let page = &self.chat.state().tools;
        if tools != (page.generation, page.title.is_empty()) {
            self.reset_tool_widgets(window, cx);
        }
        if user != self.chat.state().user {
            self.set_registration(false, window, cx);
        }
        let state = self.chat.state();
        let switched = user != state.user || active != state.active;
        if control_enter != state.control_enter {
            self.draft.update(cx, |input, cx| {
                input.set_submit_on_enter(!state.control_enter, cx);
                input.set_placeholder(state.composer_hint(), window, cx);
            });
        }
        let draft = self.draft.read(cx);
        if (switched || !draft.is_composing()) && draft.text() != state.draft.as_str() {
            self.draft.update(cx, |input, cx| {
                input.set_value(state.draft.clone(), window, cx);
                // 多行输入框写入内容后光标在开头，移到末尾才能接着输入。
                let end = state.draft.len();
                input.set_selected_range(end..end, cx);
            });
        }
        if user != state.user {
            clear(&self.room_filter, window, cx);
            clear(&self.query, window, cx);
            clear(&self.title, window, cx);
            if state.user == 0 {
                self.username.update(cx, |input, cx| {
                    input.set_value(state.username.clone(), window, cx);
                    input.focus(window, cx);
                });
            }
        }
        let next = state.sidebar.iter().position(|room| room.selected);
        if next != selected
            && let Some(index) = next
        {
            self.rooms.scroll_to_item(index);
        }
        if switched {
            self.page = Page::Conversation;
            self.account_open = false;
            if next.is_none()
                && let Some(index) = state.sidebar.iter().position(|r| r.id == state.active)
            {
                self.rooms.scroll_to_item(index);
            }
        }
        if revision != state.anchor_revision
            && let Some(index) = state.messages.iter().position(|m| m.id == state.anchor)
        {
            self.timeline
                .scroll_to_top_of_item(index + usize::from(state.more_history));
        } else if switched || revision != state.anchor_revision {
            self.timeline.scroll_to_bottom();
        } else if let last = state.feed().last()
            && latest != last.map(|m| m.id)
        {
            if latest.is_none() || self.at_bottom() || last.is_some_and(|m| m.mine) {
                self.timeline.scroll_to_bottom();
            }
        } else if let Some(id) = first
            && let Some(index) = state.messages.iter().position(|m| m.id == id)
            && index > 0
        {
            self.timeline
                .scroll_to_top_of_item(index + usize::from(state.more_history));
        }
        let unused = self.pictures.sync(&self.chat, |w, h, pixels| {
            ToolWidget::texture((w, h, pixels.to_vec())).expect("缩略图像素完整")
        });
        for image in unused {
            cx.drop_image(image, Some(window));
        }
        cx.notify();
    }
}

fn main() {
    chat_ui_core::UiScale::configure_backend("GPUI_X11_SCALE_FACTOR");
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            gpui_component::init(cx);
            gpui_component::set_locale("zh-CN");
            let bounds = Bounds::centered(None, size(px(1080.), px(740.)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(800.), px(560.))),
                    ..Default::default()
                },
                |window, cx| {
                    window.set_window_title("Chat · GPUI");
                    let view = cx.new(|cx| Desktop::new(window, cx));
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(error) = opening.await {
                    eprintln!("无法打开 Chat 窗口：{error}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
