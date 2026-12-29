mod bubble;
mod tools;

use super::Event;
use chat_ui_core::{
    Action, Chat, Message, PICTURE_SIZE, Receipt, SidebarRow as Room, State, Thumbnail,
    theme::TitleBar,
};
use relm4::{
    Sender,
    gtk::{
        self, Align,
        Orientation::{Horizontal, Vertical},
        glib, pango,
        prelude::*,
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Events = Sender<Event>;

// GTK 的字符串参数以 NUL 结尾，服务端返回的文本可能含有此字符。
fn display_text(text: &str) -> String {
    text.replace('\0', "�")
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(display_text(text))
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    label.add_css_class(class);
    label
}

fn avatar(initial: &str, index: usize, class: &str) -> gtk::Label {
    let icon = label(initial, class);
    icon.set_xalign(0.5);
    icon.set_valign(Align::Center);
    icon.add_css_class("avatar");
    icon.add_css_class(&format!("avatar-{index}"));
    icon
}

fn room_avatar(room: &Room) -> gtk::Widget {
    let icon = avatar(&room.initial, room.avatar_index, "room-avatar");
    if !room.peer_online {
        return icon.upcast();
    }
    let overlay = gtk::Overlay::builder()
        .child(&icon)
        .valign(Align::Center)
        .build();
    let dot = gtk::Box::builder()
        .halign(Align::End)
        .valign(Align::End)
        .can_target(false)
        .css_classes(["presence"])
        .build();
    overlay.add_overlay(&dot);
    overlay.upcast()
}

fn button(text: &str, events: &Events, event: Event) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    let events = events.clone();
    button.connect_clicked(move |_| events.emit(event.clone()));
    button
}

fn entry(hint: &str, events: &Events, event: Event) -> gtk::Entry {
    let field = gtk::Entry::builder()
        .placeholder_text(hint)
        .hexpand(true)
        .build();
    let events = events.clone();
    field.connect_activate(move |_| events.emit(event.clone()));
    field
}

fn scroll(content: &gtk::Box) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(content)
        .build()
}

fn clear(content: &gtk::Box) {
    while let Some(row) = content.first_child() {
        content.remove(&row);
    }
}

pub struct Login {
    form: gtk::Box,
    server: gtk::Entry,
    username: gtk::Entry,
    login_username: String,
    recent: gtk::MenuButton,
    password: gtk::Entry,
    confirmation: gtk::Entry,
    hint: gtk::Label,
    toggle: gtk::Button,
    submit: gtk::Button,
}

impl Login {
    fn new(state: &State, events: &Events) -> Self {
        let form = gtk::Box::new(Vertical, 8);
        form.set_halign(Align::Center);
        form.set_valign(Align::Center);
        form.set_width_request(408);
        form.add_css_class("card");
        form.append(&label("Chat", "brand"));
        form.append(&label("登录或注册", "heading"));
        let server = gtk::Entry::builder()
            .placeholder_text("服务器地址")
            .text(&state.server)
            .build();
        let username = gtk::Entry::builder()
            .placeholder_text("账号")
            .text(display_text(&state.username))
            .hexpand(true)
            .build();
        let recent = gtk::MenuButton::builder()
            .icon_name("pan-down-symbolic")
            .tooltip_text("最近账号")
            .build();
        let password = gtk::Entry::builder().placeholder_text("密码").build();
        let confirmation = entry("再次输入密码", events, Event::Login);
        confirmation.set_visible(false);
        for field in [&password, &confirmation] {
            field.set_visibility(false);
            field.set_input_purpose(gtk::InputPurpose::Password);
        }
        let next = confirmation.clone();
        let submit = events.clone();
        password.connect_activate(move |_| {
            if WidgetExt::is_visible(&next) {
                next.grab_focus();
            } else {
                submit.emit(Event::Login);
            }
        });
        let next = password.clone();
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            if modifiers.is_empty() && matches!(key, gtk::gdk::Key::Tab | gtk::gdk::Key::Return) {
                next.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        username.add_controller(keys);
        form.append(&label("服务器", "meta"));
        form.append(&server);
        form.append(&label("账号", "meta"));
        let account = gtk::Box::new(Horizontal, 4);
        account.append(&username);
        account.append(&recent);
        form.append(&account);
        form.append(&label("密码", "meta"));
        form.append(&password);
        let hint = label("已保存会话时，可留空密码直接登录", "meta");
        form.append(&hint);
        form.append(&confirmation);
        let actions = gtk::Box::new(Horizontal, 10);
        let submit = button("登录", events, Event::Login);
        submit.add_css_class("primary");
        submit.set_hexpand(true);
        actions.append(&submit);
        let toggle = button("注册", events, Event::ToggleRegistration);
        actions.append(&toggle);
        form.append(&actions);
        let login = Self {
            form,
            server,
            username,
            login_username: String::new(),
            recent,
            password,
            confirmation,
            hint,
            toggle,
            submit,
        };
        login.set_accounts(&state.recent_accounts);
        login
    }

    fn set_accounts(&self, accounts: &[String]) {
        if accounts.is_empty() {
            self.recent.set_popover(None::<&gtk::Popover>);
            self.recent.set_visible(false);
            return;
        }
        let menu = gtk::Popover::new();
        let choices = gtk::Box::new(Vertical, 2);
        for account in accounts {
            let name = display_text(account);
            let item = gtk::Button::with_label(&name);
            item.add_css_class("flat");
            let menu = menu.downgrade();
            let username = self.username.clone();
            let password = self.password.clone();
            item.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    menu.popdown();
                }
                username.set_text(&name);
                password.set_text("");
                password.grab_focus();
            });
            choices.append(&item);
        }
        menu.set_child(Some(&choices));
        self.recent.set_popover(Some(&menu));
        self.recent.set_visible(!self.registering());
    }

    pub fn action(&self) -> Action {
        Action::Login {
            server: self.server.text().into(),
            username: self.username.text().into(),
            password: self.password.text().into(),
            confirmation: self.registering().then(|| self.confirmation.text().into()),
        }
    }

    fn registering(&self) -> bool {
        WidgetExt::is_visible(&self.confirmation)
    }

    fn set_registration(&mut self, enabled: bool) {
        if enabled {
            self.login_username = self.username.text().into();
            self.username.set_text("");
        } else if self.registering() {
            self.username
                .set_text(&std::mem::take(&mut self.login_username));
        }
        self.recent
            .set_visible(!enabled && self.recent.popover().is_some());
        self.confirmation.set_visible(enabled);
        self.confirmation.set_text("");
        self.password.set_text("");
        self.hint.set_text(if enabled {
            "确认密码"
        } else {
            "已保存会话时，可留空密码直接登录"
        });
        self.toggle
            .set_label(if enabled { "返回登录" } else { "注册" });
    }

    pub fn toggle_registration(&mut self) {
        self.set_registration(!self.registering());
        self.username.grab_focus();
    }
}

fn bubble_tail(mine: bool) -> gtk::DrawingArea {
    let tail = gtk::DrawingArea::builder()
        .halign(if mine { Align::End } else { Align::Start })
        .valign(Align::End)
        .can_target(false)
        .css_classes(["bubble-tail", if mine { "outgoing" } else { "incoming" }])
        .build();
    tail.set_draw_func(move |area, cr, width, height| {
        let (w, h) = (f64::from(width), f64::from(height));
        let color = area.style_context().color();
        cr.set_source_rgb(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
        );
        if mine {
            cr.translate(w, 0.);
            cr.scale(-1., 1.);
        }
        cr.move_to(w, 0.);
        cr.curve_to(w - 2.5, h - 4.5, w - 4.5, h - 1.5, 0., h);
        cr.curve_to(w - 5.5, h + 0.3, w - 3., h - 0.3, w, h - 2.);
        let _ = cr.fill();
    });
    tail
}

fn receipt(status: Receipt) -> gtk::DrawingArea {
    let mark = gtk::DrawingArea::builder()
        .content_width(17)
        .content_height(10)
        .can_target(false)
        .css_classes(["receipt"])
        .build();
    if status == Receipt::Read {
        mark.add_css_class("read");
    }
    mark.set_draw_func(move |area, cr, _, height| {
        let color = area.style_context().color();
        cr.set_source_rgb(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
        );
        cr.set_line_width(1.4);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        let y = f64::from(height) / 2.;
        let check = |x| {
            cr.move_to(x, y);
            cr.line_to(x + 3., y + 3.);
            cr.line_to(x + 8., y - 3.);
        };
        if status == Receipt::Read {
            check(0.);
        }
        check(5.);
        let _ = cr.stroke();
    });
    mark
}

fn message_markup(message: &Message) -> String {
    let mut markup = String::new();
    for run in &message.rich.runs {
        let style = run.style;
        let mut text = glib::markup_escape_text(&display_text(&run.text)).to_string();
        for (active, tag) in [
            (style.bold, "b"),
            (style.italic, "i"),
            (style.code, "tt"),
            (style.strike, "s"),
        ] {
            if active {
                text = format!("<{tag}>{text}</{tag}>");
            }
        }
        if let Some(index) = style.link {
            text = format!(r#"<a href="{index}">{text}</a>"#);
        }
        markup.push_str(&text);
    }
    markup
}

fn picture(hint: &str, thumbnail: Option<&Thumbnail>) -> gtk::Button {
    let [width, height] = PICTURE_SIZE.map(i32::from);
    let content: gtk::Widget = match thumbnail {
        Some(thumbnail) => {
            let pixels = thumbnail.pixels();
            let texture = gtk::gdk::MemoryTexture::new(
                pixels.width() as i32,
                pixels.height() as i32,
                gtk::gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from(pixels.as_raw()),
                pixels.width() as usize * 4,
            );
            gtk::Picture::for_paintable(&texture).upcast()
        }
        None => gtk::Label::new(Some(hint)).upcast(),
    };
    // 图片的自然尺寸是逻辑尺寸的两倍，由外框限定大小。
    let frame = gtk::Overlay::new();
    frame.set_size_request(width, height);
    frame.add_overlay(&content);
    let button = gtk::Button::builder()
        .child(&frame)
        .halign(Align::Start)
        .css_classes(["picture"])
        .build();
    button.set_cursor_from_name(Some("pointer"));
    button.update_property(&[gtk::accessible::Property::Label("查看图片")]);
    button
}

fn message_row(
    message: &Message,
    state: &State,
    thumbnail: Option<&Thumbnail>,
    events: &Events,
) -> gtk::Box {
    let row = gtk::Box::new(Vertical, 0);
    if !message.day.is_empty() {
        let day = label(&message.day, "day");
        day.set_halign(Align::Center);
        row.append(&day);
    }
    if message.id == state.first_unread {
        row.append(&label("未读消息", "day"));
    }
    if message.reply_to > 0 {
        let jump = button(
            "↩ 查看引用",
            events,
            Event::Locate(state.active, message.reply_to),
        );
        jump.set_halign(Align::Start);
        row.append(&jump);
    }
    let bubble = gtk::Box::new(Vertical, 0);
    bubble.add_css_class("bubble");
    let mid = message.id;
    if state.selected.contains(&mid) {
        bubble.add_css_class("picked");
    }
    let gesture = gtk::GestureClick::new();
    gesture.set_button(0);
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let output = events.clone();
    gesture.connect_pressed(move |gesture, count, _, _| {
        use gtk::gdk::ModifierType;
        let mods = gesture.current_event_state();
        let action = match gesture.current_button() {
            3 => Event::MessageMenu(mid),
            1 if count == 2 && (mods & gtk::accelerator_get_default_mod_mask()).is_empty() => {
                Event::QuickReply(mid)
            }
            1 if mods.intersects(
                ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK | ModifierType::META_MASK,
            ) =>
            {
                Event::SelectMessage(mid, mods.contains(ModifierType::SHIFT_MASK))
            }
            _ => return,
        };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let _ = output.send(action);
    });
    bubble.add_controller(gesture);
    if message.mine {
        bubble.add_css_class("mine");
    }
    if message.attached {
        bubble.add_css_class("attached");
    }
    if !message.heading.is_empty() {
        bubble.append(&label(&message.heading, "sender"));
    }
    if let Some(status) = message.picture {
        let picture = picture(status.hint(), thumbnail);
        let output = events.clone();
        picture.connect_clicked(move |_| {
            let _ = output.send(Event::OpenPicture(mid));
        });
        bubble.append(&picture);
    }
    let body = gtk::Label::builder()
        .label(message_markup(message))
        .use_markup(true)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .selectable(true)
        .xalign(0.0)
        .build();
    let id = message.id;
    let notify = events.clone();
    body.connect_activate_link(move |_, target| {
        if let Ok(index) = target.parse() {
            let _ = notify.send(Event::ReviewLink { id, index });
        }
        glib::Propagation::Stop
    });
    let meta = gtk::Box::new(Horizontal, 3);
    meta.add_css_class("message-meta");
    meta.set_valign(Align::End);
    let stamp = message.stamp();
    if !stamp.is_empty() {
        let time = label(&stamp, "timestamp");
        time.set_ellipsize(pango::EllipsizeMode::None);
        meta.append(&time);
    }
    if let Some(status) = message.receipt {
        meta.append(&receipt(status));
    }
    let content = bubble::content(&bubble, body, meta);
    let line = if message.show_avatar {
        let frame = gtk::Overlay::builder().child(&bubble).build();
        frame.add_overlay(&bubble_tail(message.mine));
        let picture = avatar(&message.initial, message.avatar_index, "author");
        picture.set_valign(Align::End);
        picture.add_css_class(if message.mine { "outgoing" } else { "incoming" });
        bubble::line(&frame, bubble, content, Some(picture), message.mine)
    } else {
        bubble.add_css_class("joined");
        let line = bubble::line(&bubble.clone(), bubble, content, None, message.mine);
        line.add_css_class(if message.mine {
            "reserve-right"
        } else {
            "reserve-left"
        });
        line
    };
    line.add_css_class(if message.attached {
        "continuation"
    } else {
        "first"
    });
    row.append(&line);
    row
}

/// 等待定位的消息和它到顶部的距离，消息编号为 0 时定位到末尾。
type Anchor = Rc<Cell<Option<(i64, i32)>>>;
type Rows = Rc<RefCell<Vec<(i64, gtk::Box)>>>;

/// 布局完成后、绘制之前调用，使新内容第一次出现时已在正确的位置。
fn settle(timeline: &gtk::ScrolledWindow, rows: &Rows, anchor: &Anchor) {
    let Some((message, offset)) = anchor.get() else {
        return;
    };
    let rows = rows.borrow();
    if !timeline.is_mapped() || rows.last().is_none_or(|(_, row)| row.height() == 0) {
        return;
    }
    anchor.set(None);
    let scroll = timeline.vadjustment();
    if message == 0 {
        scroll.set_value(scroll.upper() - scroll.page_size());
    } else if let Some((_, row)) = rows.iter().find(|(id, _)| *id == message)
        && let Some(rect) = row.compute_bounds(timeline)
    {
        scroll.set_value(scroll.value() + f64::from(rect.y()) - f64::from(offset));
    }
}

/// 开头和末尾各有多少项可以沿用。加载更早的消息时，末尾的行不必重建。
fn kept<T>(new: &[T], old: &[T], same: impl Fn(&T, &T) -> bool) -> (usize, usize) {
    let shorter = new.len().min(old.len());
    let start = new.iter().zip(old).take_while(|(a, b)| same(a, b)).count();
    let pairs = new.iter().rev().zip(old.iter().rev()).take(shorter - start);
    (start, pairs.take_while(|(a, b)| same(a, b)).count())
}

pub struct Conversation {
    page: gtk::Box,
    title: gtk::Label,
    subtitle: gtk::Label,
    picture: gtk::Label,
    leave: gtk::Button,
    pin: gtk::Box,
    history: gtk::Button,
    messages: gtk::Box,
    rows: Rows,
    timeline: gtk::ScrolledWindow,
    newer: gtk::Button,
    selection: gtk::Button,
    latest: gtk::Button,
    back: gtk::Button,
    anchor: Anchor,
    reply: gtk::Box,
    reply_preview: gtk::Label,
    compose: gtk::Box,
    markdown: gtk::Button,
    hint: gtk::Label,
    input: gtk::TextView,
    control_enter: Rc<Cell<bool>>,
    edited: Rc<Cell<bool>>,
    active: i64,
}

fn composer(events: &Events, mode: Rc<Cell<bool>>) -> gtk::TextView {
    let input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .accepts_tab(false)
        .left_margin(10)
        .right_margin(10)
        .top_margin(6)
        .bottom_margin(6)
        .build();
    input.add_css_class("composer");
    let composing = Rc::new(Cell::new(false));
    let preedit = composing.clone();
    input.connect_preedit_changed(move |_, text| preedit.set(!text.is_empty()));
    let sender = events.clone();
    let buffer = input.buffer();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, mods| {
        use gtk::gdk::{Key, ModifierType as M};
        if composing.get() {
            return glib::Propagation::Proceed;
        }
        let plain = (mods & gtk::accelerator_get_default_mod_mask()).is_empty();
        let event = match key {
            Key::Up if plain && buffer.char_count() == 0 => Event::EditLast,
            Key::Escape if plain => Event::Escape,
            Key::Return | Key::KP_Enter
                if !mods.intersects(M::SHIFT_MASK | M::ALT_MASK | M::SUPER_MASK | M::META_MASK)
                    && (!mode.get() || mods.contains(M::CONTROL_MASK)) =>
            {
                Event::Send
            }
            _ => return glib::Propagation::Proceed,
        };
        sender.emit(event);
        glib::Propagation::Stop
    });
    input.add_controller(keys);
    input
}

impl Conversation {
    fn new(events: &Events) -> Self {
        let page = gtk::Box::new(Vertical, 0);
        let header = gtk::Box::new(Horizontal, 0);
        header.add_css_class("room-header");
        let picture = avatar("", 0, "room-icon");
        let titles = gtk::Box::new(Vertical, 0);
        titles.set_hexpand(true);
        titles.set_valign(Align::Center);
        let title = label("请选择会话", "strong");
        let subtitle = label("", "meta");
        titles.append(&title);
        titles.append(&subtitle);
        let leave = button("频道设置", events, Event::ConfirmLeave);
        leave.set_visible(false);
        header.append(&picture);
        header.append(&titles);
        leave.set_valign(Align::Center);
        let back = button("返回原位", events, Event::GoBack);
        let newer = button("下一页", events, Event::Newer);
        let latest = button("最新", events, Event::Latest);
        let selection = button("已选消息", events, Event::SelectionMenu);
        for control in [&selection, &back, &newer, &latest] {
            control.set_visible(false);
            control.set_valign(Align::Center);
            header.append(control);
        }
        header.append(&leave);
        page.append(&header);
        let pin = gtk::Box::new(Horizontal, 8);
        pin.set_visible(false);
        page.append(&pin);
        let history = button("加载更早的消息", events, Event::History);
        history.set_halign(Align::Center);
        history.set_visible(false);
        page.append(&history);
        let messages = gtk::Box::new(Vertical, 0);
        messages.add_css_class("messages");
        let timeline = scroll(&messages);
        let rows = Rows::default();
        let anchor = Anchor::default();
        let (shown, target) = (rows.clone(), anchor.clone());
        timeline.connect_realize(move |timeline| {
            let (view, shown, target) = (timeline.downgrade(), shown.clone(), target.clone());
            if let Some(clock) = timeline.frame_clock() {
                clock.connect_layout(move |_| {
                    if let Some(view) = view.upgrade() {
                        settle(&view, &shown, &target);
                    }
                });
            }
        });
        page.append(&timeline);
        let hint = label("", "meta");
        hint.set_xalign(0.5);
        hint.add_css_class("compose");
        page.append(&hint);
        let reply = gtk::Box::new(Horizontal, 8);
        reply.add_css_class("compose");
        reply.set_visible(false);
        let reply_preview = label("", "meta");
        reply_preview.set_hexpand(true);
        reply.append(&reply_preview);
        reply.append(&button("取消回复", events, Event::CancelReply));
        page.append(&reply);
        let compose = gtk::Box::new(Horizontal, 10);
        compose.add_css_class("compose");
        let control_enter = Rc::new(Cell::new(false));
        let input = composer(events, control_enter.clone());
        let edited = Rc::new(Cell::new(false));
        let dirty = edited.clone();
        let sender = events.clone();
        input.buffer().connect_changed(move |_| {
            dirty.set(true);
            sender.emit(Event::Edited);
        });
        compose.append(
            &gtk::ScrolledWindow::builder()
                .height_request(42)
                .hexpand(true)
                .child(&input)
                .build(),
        );
        let markdown = button("MD", events, Event::Markdown);
        markdown.set_tooltip_text(Some("使用 Markdown"));
        compose.append(&markdown);
        for (name, event) in [
            ("表情", Event::Emoji),
            ("@", Event::Mention),
            ("附件", Event::Attach),
        ] {
            compose.append(&button(name, events, event));
        }
        let send = button("发送", events, Event::Send);
        send.add_css_class("primary");
        compose.append(&send);
        page.append(&compose);
        Self {
            page,
            title,
            subtitle,
            picture,
            leave,
            pin,
            history,
            messages,
            rows,
            timeline,
            selection,
            back,
            newer,
            latest,
            anchor,
            reply,
            reply_preview,
            compose,
            markdown,
            hint,
            input,
            control_enter,
            edited,
            active: 0,
        }
    }

    pub fn focus_input(&self) {
        self.input.grab_focus();
    }

    pub fn text(&self) -> String {
        let buffer = self.input.buffer();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .into()
    }

    pub fn picker(&self, action: Action) -> Action {
        let buffer = self.input.buffer();
        let cursor = buffer.cursor_position() as usize;
        let (a, b) = buffer
            .selection_bounds()
            .map_or((cursor, cursor), |(a, b)| {
                (a.offset() as usize, b.offset() as usize)
            });
        action.at_chars(&self.text(), a, b)
    }
    pub fn take_edit(&self) -> Option<Action> {
        self.edited.replace(false).then(|| Action::Edit {
            id: self.active,
            text: self.text(),
        })
    }

    fn at_bottom(&self) -> bool {
        let scrollbar = self.timeline.vadjustment();
        scrollbar.value() + scrollbar.page_size() >= scrollbar.upper() - 1.0
    }

    fn render(&mut self, chat: &Chat, previous: &State, events: &Events) {
        let state = chat.state();
        if state.background != previous.background || state.user != previous.user {
            self.timeline
                .remove_css_class(&format!("wallpaper-{}", previous.background.name()));
            self.timeline
                .add_css_class(&format!("wallpaper-{}", state.background.name()));
        }
        self.active = state.active;
        self.title.set_text(&display_text(if state.active == 0 {
            &state.read_only_hint
        } else {
            &state.title
        }));
        self.subtitle.set_text(&display_text(&state.subtitle));
        self.subtitle.set_visible(!state.subtitle.is_empty());
        self.picture.set_visible(state.active != 0);
        self.picture.set_text(&display_text(&state.initial));
        if previous.avatar_index != state.avatar_index {
            self.picture
                .remove_css_class(&format!("avatar-{}", previous.avatar_index));
            self.picture
                .add_css_class(&format!("avatar-{}", state.avatar_index));
        }
        self.leave.set_visible(state.channel);
        if state.pin != previous.pin {
            while let Some(child) = self.pin.first_child() {
                self.pin.remove(&child);
            }
            self.pin.set_visible(state.pin.is_some());
            if let Some(pin) = &state.pin {
                let jump = button("", events, Event::Locate(state.active, pin.message));
                jump.set_child(Some(&label(&pin.summary, "pin")));
                jump.set_hexpand(true);
                self.pin.append(&jump);
                if pin.can_unpin {
                    self.pin
                        .append(&button("取消置顶消息", events, Event::Unpin(pin.message)));
                }
            }
        }
        self.pin.set_sensitive(state.online);
        self.history.set_visible(state.more_history);
        self.control_enter.set(state.control_enter);
        if state.markdown {
            self.markdown.add_css_class("primary");
        } else {
            self.markdown.remove_css_class("primary");
        }
        self.reply
            .set_visible(state.writable && !state.reply_preview.is_empty());
        if state.reply_preview != previous.reply_preview {
            self.reply_preview
                .set_text(&display_text(&state.reply_preview));
        }
        self.compose.set_visible(state.writable);
        if state.writable && state.active != previous.active {
            self.focus_input();
        }
        self.hint.set_visible(state.active != 0 && !state.writable);
        self.hint.set_text(&display_text(&state.read_only_hint));
        if self.text() != state.draft {
            let buffer = self.input.buffer();
            buffer.set_text(&display_text(&state.draft));
            buffer.place_cursor(&buffer.end_iter());
            self.edited.set(false);
        }
        self.selection.set_visible(!state.selected.is_empty());
        self.selection
            .set_label(&format!("已选 {} 条", state.selected.len()));
        self.back.set_visible(state.can_go_back);
        self.newer.set_visible(state.more_newer);
        self.latest.set_visible(state.more_newer);
        if state.anchor_revision != previous.anchor_revision {
            self.anchor.set(Some((state.anchor, state.anchor_offset)));
            self.timeline.queue_allocate();
        } else if !state.more_newer
            && self.at_bottom()
            && state.feed().last().map(|m| m.id) != previous.feed().last().map(|m| m.id)
        {
            self.anchor.set(Some((0, 0)));
        }
        if state.messages == previous.messages
            && state.sending == previous.sending
            && state.first_unread == previous.first_unread
            && state.selected == previous.selected
        {
            return;
        }
        let same = |a: &&Message, b: &&Message| {
            a == b
                && state.selected.contains(&a.id) == previous.selected.contains(&b.id)
                && (a.id == state.first_unread) == (b.id == previous.first_unread)
        };
        let mut rows = self.rows.borrow_mut();
        let new: Vec<_> = state.feed().collect();
        let old: Vec<_> = previous.feed().collect();
        let (start, end) = kept(&new, &old, same);
        for (_, row) in rows.drain(start..old.len() - end) {
            self.messages.remove(&row);
        }
        for (index, message) in new.iter().enumerate().take(new.len() - end).skip(start) {
            let thumbnail = chat.thumbnail(message.id).map(|image| &**image);
            let row = message_row(message, state, thumbnail, events);
            let above = index.checked_sub(1).map(|index| &rows[index].1);
            self.messages.insert_child_after(&row, above);
            rows.insert(index, (message.id, row));
        }
    }
}

pub struct Channels {
    page: gtk::Box,
    pub title: gtk::Entry,
    pub query: gtk::Entry,
    creating: gtk::ToggleButton,
    results: gtk::Box,
    more: gtk::Button,
}

impl Channels {
    fn new(events: &Events) -> Self {
        let page = gtk::Box::new(Vertical, 16);
        page.add_css_class("directory");
        let heading = gtk::Box::new(Horizontal, 10);
        let name = label("发现频道", "heading");
        name.set_hexpand(true);
        heading.append(&name);
        heading.append(&button("返回会话", events, Event::Back));
        page.append(&heading);
        let title = entry("新频道名称", events, Event::Create);
        let query = entry("搜索公开频道", events, Event::Discover);
        let search = gtk::Box::new(Horizontal, 10);
        search.append(&query);
        let find = button("搜索", events, Event::Discover);
        find.add_css_class("primary");
        search.append(&find);
        let creating = gtk::ToggleButton::with_label("创建频道");
        search.append(&creating);
        page.append(&search);
        let form = gtk::Box::new(Horizontal, 10);
        form.append(&title);
        form.append(&button("创建", events, Event::Create));
        page.append(&form);
        form.set_visible(false);
        creating.connect_toggled(move |toggle| {
            form.set_visible(toggle.is_active());
            toggle.set_label(if toggle.is_active() {
                "收起"
            } else {
                "创建频道"
            });
        });
        let results = gtk::Box::new(Vertical, 8);
        page.append(&scroll(&results));
        let more = button("加载更多频道", events, Event::MoreChannels);
        more.set_visible(false);
        page.append(&more);
        Self {
            page,
            title,
            query,
            creating,
            results,
            more,
        }
    }

    fn render(&self, state: &State, events: &Events) {
        clear(&self.results);
        for channel in &state.channels {
            let row = gtk::Box::new(Horizontal, 14);
            row.add_css_class("bubble");
            let details = gtk::Box::new(Vertical, 6);
            details.set_hexpand(true);
            details.append(&label(&channel.title, "strong"));
            details.append(&label(&channel.detail, "meta"));
            row.append(&details);
            if channel.subscribed {
                row.append(&button("打开", events, Event::Open(channel.id)));
            } else {
                let subscribe = button("订阅", events, Event::Subscribe(channel.id));
                subscribe.add_css_class("primary");
                row.append(&subscribe);
            }
            self.results.append(&row);
        }
    }
}

struct WorkspaceTitle {
    strip: gtk::Overlay,
    caption: gtk::Label,
    connection: gtk::Label,
    identity: gtk::Label,
    tools: gtk::Box,
    bar: &'static TitleBar,
}

impl WorkspaceTitle {
    fn new(bar: &'static TitleBar, tools: gtk::Box) -> Self {
        let caption = label("Chat", "app-title");
        let strip = gtk::Overlay::builder()
            .child(&caption)
            .css_classes(["title-strip"])
            .build();
        let connection = label("", "connection");
        connection.set_halign(Align::End);
        strip.add_overlay(&connection);
        let identity = label("", "identity");
        identity.set_xalign(1.);
        identity.set_ellipsize(pango::EllipsizeMode::Start);
        let title = Self {
            strip,
            caption,
            connection,
            identity,
            tools,
            bar,
        };
        title.layout(true);
        title
    }

    fn layout(&self, chatting: bool) {
        let modern = chatting && !self.bar.show_title;
        self.strip.set_visible(chatting && self.bar.show_title);
        self.caption
            .set_xalign(if self.bar.center_title { 0.5 } else { 0. });
        self.caption.set_margin_start(if self.bar.center_title {
            0
        } else {
            self.bar.margins[0].into()
        });
        self.identity.set_visible(modern);
        if modern {
            self.tools.add_css_class("expanded");
        } else {
            self.tools.remove_css_class("expanded");
        }
    }

    fn update(&self, username: &str, online: bool) {
        let status = if online { "在线" } else { "重连中" };
        self.connection.set_text(status);
        self.identity
            .set_text(&format!("{} · {status}", display_text(username)));
    }
}

pub struct View {
    previous: State,
    notice_bar: gtk::Box,
    notice: gtk::Label,
    pub login: Login,
    home: gtk::Box,
    pub tools: tools::Panel,
    workspace_title: WorkspaceTitle,
    username: gtk::Label,
    menu: gtk::Popover,
    status: gtk::Label,
    pub room_search: gtk::SearchEntry,
    rooms: gtk::Box,
    empty_rooms: gtk::Label,
    room_scroll: gtk::ScrolledWindow,
    pages: gtk::Stack,
    pub conversation: Conversation,
    pub channels: Channels,
}

#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "ChatRoomDrag")]
struct DragRoom(i64);

fn enable_room_drag(item: &gtk::Button, room: &Room, events: &Events) {
    use gtk::gdk::{ContentProvider, DragAction};
    if room.key.starts_with('r') {
        let drag = gtk::DragSource::new();
        drag.set_actions(DragAction::MOVE);
        drag.set_content(Some(&ContentProvider::for_value(
            &DragRoom(room.id).to_value(),
        )));
        item.add_controller(drag);
    }
    if room.key.starts_with(['f', 'r']) {
        let key = room.key.clone();
        let room_id = room.id;
        let target = gtk::DropTarget::new(DragRoom::static_type(), DragAction::MOVE);
        let events = events.clone();
        target.connect_drop(move |_, payload, _, _| {
            let Ok(DragRoom(id)) = payload.get::<DragRoom>() else {
                return false;
            };
            if id == room_id {
                return false;
            }
            events.emit(Event::MoveRoom {
                id,
                target: key.clone(),
            });
            true
        });
        item.add_controller(target);
    }
}

fn room_row(room: &Room, events: &Events) -> gtk::Button {
    let item = button("", events, Event::Sidebar(room.key.clone()));
    enable_room_drag(&item, room, events);
    if room.peer_online {
        item.update_property(&[gtk::accessible::Property::Description("在线")]);
    }
    item.add_css_class("room");
    let row = gtk::Box::new(Horizontal, 11);
    row.append(&room_avatar(room));
    let details = gtk::Box::new(Vertical, 4);
    details.set_valign(Align::Center);
    let line = gtk::Box::new(Horizontal, 8);
    let title = label(&room.title, "strong");
    title.set_hexpand(true);
    line.append(&title);
    line.append(&label(&room.time, "room-time"));
    details.append(&line);
    let preview = gtk::Box::new(Horizontal, 8);
    let last = label(&room.preview, "room-preview");
    last.set_hexpand(true);
    preview.append(&last);
    if !room.unread_label.is_empty() {
        let badge = label(&room.unread_label, "unread");
        badge.set_xalign(0.5);
        preview.append(&badge);
    }
    details.append(&preview);
    row.append(&details);
    item.set_child(Some(&row));
    item
}

fn conversation_keys(
    conversation: &Conversation,
    search: &gtk::SearchEntry,
    menu: &gtk::Popover,
    events: &Events,
) -> gtk::EventControllerKey {
    use gtk::gdk::{Key, ModifierType as Mod};

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let page = conversation.page.clone();
    let input = conversation.input.clone();
    let menu = menu.clone();
    let events = events.clone();
    let search = search.clone();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if !page.is_mapped() || menu.is_visible() {
            return glib::Propagation::Proceed;
        }
        let modifiers = modifiers & gtk::accelerator_get_default_mod_mask();
        let focused = search.focus_child().is_some() || search.has_focus();
        let navigate = |key: &str| Event::SearchKey(key.into());
        let shortcut = match key {
            Key::f | Key::F if modifiers == Mod::CONTROL_MASK => {
                search.grab_focus();
                search.set_text("");
                Some(navigate("scope"))
            }
            Key::f | Key::F if modifiers == Mod::CONTROL_MASK | Mod::SHIFT_MASK => {
                Some(Event::Search)
            }
            Key::a | Key::A if modifiers == Mod::CONTROL_MASK | Mod::ALT_MASK => {
                Some(Event::Capture)
            }
            Key::v | Key::V if modifiers == Mod::CONTROL_MASK | Mod::SHIFT_MASK => {
                Some(Event::PastePicture)
            }
            Key::F3 if modifiers.is_empty() => Some(navigate("next")),
            Key::F3 if modifiers == Mod::SHIFT_MASK => Some(navigate("previous")),
            Key::Up if focused && modifiers.is_empty() => Some(navigate("up")),
            Key::Down if focused && modifiers.is_empty() => Some(navigate("down")),
            Key::Escape if focused && modifiers.is_empty() && !search.text().is_empty() => {
                search.set_text("");
                return glib::Propagation::Stop;
            }
            Key::Escape if focused && modifiers.is_empty() => Some(navigate("escape")),
            Key::Escape if modifiers.is_empty() && !input.has_focus() => Some(Event::Escape),
            _ => None,
        };
        if let Some(action) = shortcut {
            events.emit(action);
            return glib::Propagation::Stop;
        }
        let previous = match key {
            Key::Tab if modifiers == Mod::CONTROL_MASK => false,
            Key::Tab | Key::ISO_Left_Tab if modifiers == Mod::CONTROL_MASK | Mod::SHIFT_MASK => {
                true
            }
            Key::Down if modifiers == Mod::ALT_MASK => false,
            Key::Up if modifiers == Mod::ALT_MASK => true,
            _ => return glib::Propagation::Proceed,
        };
        events.emit(Event::Adjacent { previous });
        glib::Propagation::Stop
    });
    keys
}

impl View {
    pub fn new(
        root: &gtk::ApplicationWindow,
        state: &State,
        events: &Events,
        selector: gtk::DropDown,
        title_bar: &'static TitleBar,
    ) -> Self {
        if state.reduce_motion
            && let Some(settings) = gtk::Settings::default()
        {
            settings.set_gtk_enable_animations(false);
        }
        let content = gtk::Box::new(Vertical, 0);
        crate::scale::attach(root, &content);
        let notice_bar = gtk::Box::new(Horizontal, 10);
        notice_bar.add_css_class("notice");
        let notice = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .lines(4)
            .ellipsize(pango::EllipsizeMode::End)
            .wrap_mode(pango::WrapMode::WordChar)
            .build();
        notice_bar.append(&notice);
        notice_bar.append(&button("关闭", events, Event::Dismiss));
        notice_bar.set_visible(false);
        content.append(&notice_bar);
        let login = Login::new(state, events);
        login.form.set_vexpand(true);
        content.append(&login.form);

        let home = gtk::Box::new(Vertical, 0);
        let workspace = gtk::Box::new(Horizontal, 0);
        home.set_visible(false);
        content.append(&home);
        let sidebar = gtk::Box::new(Vertical, 0);
        sidebar.set_hexpand(false);
        sidebar.add_css_class("sidebar");
        workspace.append(&sidebar);
        workspace.append(&gtk::Separator::new(Vertical));
        let menu = gtk::Popover::new();
        let options = gtk::Box::new(Vertical, 6);
        let username = label("", "heading");
        username.set_max_width_chars(24);
        let status = label("", "accent");
        options.append(&username);
        options.append(&status);
        options.append(&gtk::Separator::new(Horizontal));
        let caption = label("外观主题", "meta");
        caption.set_mnemonic_widget(Some(&selector));
        options.append(&caption);
        options.append(&selector);
        for (caption, event) in [
            ("工具", Event::Tools),
            ("刷新", Event::Refresh),
            ("退出登录", Event::Logout),
        ] {
            let item = button(caption, events, event);
            let popover = menu.downgrade();
            item.connect_clicked(move |_| {
                if let Some(menu) = popover.upgrade() {
                    menu.popdown();
                }
            });
            options.append(&item);
        }
        let notify = events.clone();
        selector.connect_selected_notify(move |dropdown| {
            if let Some(&mode) = super::Preference::ALL.get(dropdown.selected() as usize) {
                let _ = notify.send(Event::Theme(mode));
            }
        });
        menu.set_child(Some(&options));

        let tools = gtk::Box::new(Horizontal, 0);
        tools.add_css_class("room-tools");
        tools.append(
            &gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .tooltip_text("账户菜单")
                .valign(Align::Center)
                .popover(&menu)
                .build(),
        );
        let room_search = gtk::SearchEntry::builder()
            .placeholder_text("搜索")
            .tooltip_text("搜索会话")
            .hexpand(true)
            .valign(Align::Center)
            .build();
        let notify = events.clone();
        room_search.connect_changed(move |field| {
            if field.is_mapped() {
                notify.emit(Event::FilterRooms);
            }
        });
        let notify = events.clone();
        room_search.connect_activate(move |_| notify.emit(Event::SearchKey("enter".into())));
        room_search.connect_stop_search(|field| field.set_text(""));
        tools.append(&room_search);
        let discover = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text("发现频道")
            .valign(Align::Center)
            .build();
        let notify = events.clone();
        discover.connect_clicked(move |_| notify.emit(Event::Discover));
        tools.append(&discover);
        sidebar.append(&tools);
        let empty_rooms = label("没有匹配的会话", "meta");
        empty_rooms.set_xalign(0.5);
        empty_rooms.set_margin_top(12);
        sidebar.append(&empty_rooms);
        let rooms = gtk::Box::new(Vertical, 0);
        let room_scroll = scroll(&rooms);
        sidebar.append(&room_scroll);

        let pages = gtk::Stack::builder().hexpand(true).build();
        let conversation = Conversation::new(events);
        let channels = Channels::new(events);
        pages.add_child(&conversation.page);
        pages.add_child(&channels.page);
        workspace.append(&pages);
        let workspace_title = WorkspaceTitle::new(title_bar, tools);
        conversation.page.prepend(&workspace_title.identity);
        home.append(&workspace_title.strip);
        home.append(&workspace);
        root.add_controller(conversation_keys(
            &conversation,
            &room_search,
            &menu,
            events,
        ));
        let tools = tools::Panel::new(&content, events);
        login.username.grab_focus();
        Self {
            previous: state.clone(),
            notice_bar,
            notice,
            login,
            home,
            tools,
            workspace_title,
            username,
            menu,
            status,
            room_search,
            rooms,
            empty_rooms,
            room_scroll,
            pages,
            conversation,
            channels,
        }
    }

    pub fn reading(&self, root: &gtk::ApplicationWindow) -> Option<(Action, Option<Action>)> {
        let chat = &self.conversation;
        if !chat.page.is_mapped() || self.previous.messages.is_empty() {
            return None;
        }
        let id = self.previous.active;
        if chat.anchor.get().is_some() {
            return None;
        }
        let mut top = None;
        let mut seen = None;
        for (m, (_, row)) in self.previous.messages.iter().zip(&*chat.rows.borrow()) {
            let rect = row.compute_bounds(&chat.timeline)?;
            let end = rect.y() + rect.height();
            if rect.y() >= chat.timeline.height() as f32 {
                break;
            }
            if end > 0. && rect.height() > 0. && row.is_mapped() {
                top.get_or_insert((m.id, rect.y().round() as i32));
                if end <= chat.timeline.height() as f32 + 1. {
                    seen = Some(Action::Seen { id, message: m.id });
                }
            }
        }
        let (top, offset) = top?;
        if !root.is_active()
            || self.menu.is_visible()
            || gtk::Window::list_toplevels().iter().any(|widget| {
                widget
                    .downcast_ref::<gtk::Window>()
                    .is_some_and(|window| window.is_modal() && window.is_visible())
            })
        {
            seen = None;
        }
        Some((
            Action::Viewport {
                id,
                top,
                offset,
                bottom: chat.at_bottom(),
            },
            seen,
        ))
    }

    pub fn set_title_bar(&mut self, bar: &'static TitleBar) {
        self.workspace_title.bar = bar;
        self.workspace_title
            .layout(self.conversation.page.is_child_visible());
    }

    pub fn show_conversation(&self) {
        self.channels.creating.set_active(false);
        self.pages.set_visible_child(&self.conversation.page);
        self.workspace_title.layout(true);
    }

    pub fn show_channels(&self) {
        self.pages.set_visible_child(&self.channels.page);
        self.workspace_title.layout(false);
    }

    /// 只重建内容有变化的行，切换会话时其余行保持不动。
    fn render_rooms(&self, state: &State, events: &Events) {
        let navigating = state.sidebar.iter().any(|r| r.selected);
        let mut old = self.previous.sidebar.iter();
        let mut child = self.rooms.first_child();
        for room in &state.sidebar {
            let current = child.take();
            child = current.as_ref().and_then(|row| row.next_sibling());
            let item = match (current, old.next()) {
                (Some(item), Some(old)) if old == room => item,
                (current, _) => {
                    let item = room_row(room, events).upcast::<gtk::Widget>();
                    item.insert_before(&self.rooms, child.as_ref());
                    if let Some(current) = current {
                        self.rooms.remove(&current);
                    }
                    item
                }
            };
            if room.selected || (!navigating && room.id > 0 && room.id == state.active) {
                item.add_css_class("active");
            } else {
                item.remove_css_class("active");
            }
        }
        while let Some(row) = child {
            child = row.next_sibling();
            self.rooms.remove(&row);
        }
    }

    pub fn render(&mut self, chat: &Chat, events: &Events) {
        let state = chat.state();
        if self.previous.reduce_motion != state.reduce_motion
            && let Some(settings) = gtk::Settings::default()
        {
            if state.reduce_motion {
                settings.set_gtk_enable_animations(false);
            } else {
                settings.reset_property("gtk-enable-animations");
            }
        }
        self.notice_bar.set_visible(!state.notice.is_empty());
        self.notice.set_text(&display_text(&state.notice));
        self.login.form.set_sensitive(!state.connecting);
        self.login.submit.set_label(if state.connecting {
            "连接中…"
        } else if self.login.registering() {
            "创建账号"
        } else {
            "登录"
        });
        if self.previous.recent_accounts != state.recent_accounts {
            self.login.set_accounts(&state.recent_accounts);
        }
        if self.previous.user != state.user {
            self.login.set_registration(false);
            self.login.form.set_visible(state.user == 0);
            self.channels.title.set_text("");
            self.channels.query.set_text("");
            self.room_search.set_text("");
            if state.user == 0 {
                self.login.username.set_text(&display_text(&state.username));
                self.login.username.grab_focus();
            }
        }
        self.home
            .set_visible(state.user != 0 && state.tools.title.is_empty());
        self.tools.render(&state.tools, events);
        if self.previous.active != state.active || self.previous.user != state.user {
            self.show_conversation();
        }
        self.workspace_title.update(&state.username, state.online);
        self.username.set_text(&display_text(&state.username));
        self.status
            .set_text(if state.online { "在线" } else { "离线" });
        if self.previous.sidebar != state.sidebar || self.previous.active != state.active {
            self.render_rooms(state, events);
        }
        self.empty_rooms.set_visible(
            self.rooms.first_child().is_none() && !self.room_search.text().trim().is_empty(),
        );
        if (state.active != 0 && state.active != self.previous.active)
            || (state.sidebar != self.previous.sidebar && state.sidebar.iter().any(|r| r.selected))
        {
            let viewport = self.room_scroll.vadjustment();
            self.rooms.add_tick_callback(move |rooms, _| {
                let mut child = rooms.first_child();
                while let Some(item) = child {
                    if item.has_css_class("active") {
                        if item.height() == 0 {
                            return glib::ControlFlow::Continue;
                        }
                        let bounds = item.allocation();
                        let top = f64::from(bounds.y());
                        viewport.clamp_page(top, top + f64::from(bounds.height()));
                        break;
                    }
                    child = item.next_sibling();
                }
                glib::ControlFlow::Break
            });
        }
        self.channels.more.set_visible(state.more_channels);
        if self.previous.channels != state.channels {
            self.channels.render(state, events);
        }
        let muted = state.active != 0
            && self.previous.writable
            && !state.writable
            && self.conversation.input.has_focus();
        self.conversation.render(chat, &self.previous, events);
        // 输入框随发言权限隐藏时，焦点留在当前会话，不落到菜单按钮上。
        if muted {
            let mut child = self.rooms.first_child();
            while let Some(item) = child {
                if item.has_css_class("active") {
                    item.grab_focus();
                    break;
                }
                child = item.next_sibling();
            }
        }
        self.previous = state.clone();
    }
}

pub fn confirm_leave(root: &gtk::ApplicationWindow, state: &State, events: &Events) {
    let dialog = gtk::MessageDialog::builder()
        .modal(true)
        .transient_for(root)
        .text(if state.owner {
            "删除当前频道？"
        } else {
            "退订当前频道？"
        })
        .secondary_text(display_text(&state.title))
        .build();
    dialog.add_button("取消", gtk::ResponseType::Cancel);
    dialog.add_button(
        if state.owner {
            "确认删除"
        } else {
            "确认退订"
        },
        gtk::ResponseType::Accept,
    );
    dialog.set_default_response(gtk::ResponseType::Cancel);
    let action = Event::Leave {
        id: state.active,
        owner: state.owner,
    };
    let events = events.clone();
    dialog.connect_response(move |dialog, response| {
        if response == gtk::ResponseType::Accept {
            events.emit(action.clone());
        }
        dialog.close();
    });
    dialog.present();
}

#[cfg(test)]
mod tests {
    use super::kept;

    #[test]
    fn unchanged_rows_are_kept_at_both_ends() {
        let check = |new: &str, old: &str| {
            let chars = |s: &str| s.chars().collect::<Vec<_>>();
            kept(&chars(new), &chars(old), |a, b| a == b)
        };
        assert_eq!(check("abc", "abc"), (3, 0));
        assert_eq!(check("abcd", "abc"), (3, 0));
        assert_eq!(check("xyabc", "abc"), (0, 3));
        assert_eq!(check("aXc", "abc"), (1, 1));
        assert_eq!(check("aa", "aaa"), (2, 0));
        assert_eq!(check("", "abc"), (0, 0));
        assert_eq!(check("xyz", "abc"), (0, 0));
    }
}
