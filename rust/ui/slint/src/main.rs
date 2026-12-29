mod message;
use chat_ui_core::theme::{Preference, Rgb};
use slint::winit_030::{EventResult, winit};

use chat_ui_core::{Action, Chat, NativePictures, Receipt, ToolKind, ToolPage};
use slint::{Model, ModelRc, Timer, TimerMode, VecModel, winit_030::WinitWindowAccessor};
use std::{cell::RefCell, rc::Rc, time::Duration};

slint::slint! {
    export { ChatWindow, RoomEntry, MessageEntry, DeliveryMark, ChannelEntry, ToolEntry, Appearance, Skin, TextHit, SelectionBox } from "chat.slint";
}

fn update_entries<T: Clone + PartialEq + 'static>(
    model: ModelRc<T>,
    rows: impl Iterator<Item = T>,
) {
    let Some(model) = model.as_any().downcast_ref::<VecModel<T>>() else {
        return;
    };
    let mut count = 0;
    for (index, entry) in rows.enumerate() {
        count = index + 1;
        match model.row_data(index) {
            None => model.push(entry),
            Some(current) if current != entry => model.set_row_data(index, entry),
            _ => {}
        }
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
}

fn render_tools(ui: &ChatWindow, page: &ToolPage) {
    ui.set_tool_busy(page.busy);
    ui.set_tool_zoomable(page.zoomable);
    ui.set_tool_error(page.error.as_str().into());
    if ui.get_tool_generation() != page.generation
        || ui.get_tool_title().is_empty() != page.title.is_empty()
    {
        let rows = page
            .rows
            .iter()
            .map(|row| ToolEntry {
                label: row.label.as_str().into(),
                detail: row.detail.as_str().into(),
                field: matches!(row.kind, ToolKind::Field | ToolKind::Secret),
                multiline: row.kind == ToolKind::Text,
                secret: row.kind == ToolKind::Secret,
                note: row.kind == ToolKind::Note,
                danger: row.kind == ToolKind::Danger,
                preview: row.kind == ToolKind::Image,
                canvas: row.kind == ToolKind::Canvas,
                picture: chat_ui_core::image_pixels(&row.detail)
                    .map(|(w, h, data)| {
                        slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                            &data, w, h,
                        ))
                    })
                    .unwrap_or_default(),
            })
            .collect::<Vec<_>>();
        ui.set_tool_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_tool_overlay(Default::default());
        ui.set_tool_generation(page.generation);
    }
    ui.set_tool_title(page.title.as_str().into());
}

type Pictures = Rc<RefCell<NativePictures<slint::Image>>>;

fn render(ui: &ChatWindow, chat: &Chat, pictures: &Pictures) {
    let s = chat.state();
    let mut pictures = pictures.borrow_mut();
    pictures.sync(chat, |w, h, pixels| {
        slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(pixels, w, h))
    });
    render_tools(ui, &s.tools);
    ui.set_wallpaper(s.background as i32);
    if s.user == 0 && ui.get_connected() {
        ui.set_username(s.username.as_str().into());
    }
    if s.user == 0 {
        let recent = ui.get_recent_accounts();
        if recent.row_count() != s.recent_accounts.len()
            || recent
                .iter()
                .zip(&s.recent_accounts)
                .any(|(a, b)| a.as_str() != b)
        {
            ui.set_recent_accounts(ModelRc::new(VecModel::from(
                s.recent_accounts
                    .iter()
                    .map(|s| s.as_str().into())
                    .collect::<Vec<_>>(),
            )));
        }
    }
    ui.set_connected(s.user > 0);
    ui.set_online(s.online);
    ui.set_pin_summary(
        s.pin
            .as_ref()
            .map(|p| p.summary.as_str().into())
            .unwrap_or_default(),
    );
    ui.set_pin_message(
        s.pin
            .as_ref()
            .map(|p| p.message.to_string().into())
            .unwrap_or_default(),
    );
    ui.set_can_unpin(s.pin.as_ref().is_some_and(|p| p.can_unpin));
    ui.set_connecting(s.connecting);
    ui.set_notice(s.notice.as_str().into());
    if s.user == 0 {
        ui.set_browsing(false);
    } else {
        ui.set_username(s.username.as_str().into());
    }
    let id = if s.active > 0 {
        s.active.to_string()
    } else {
        String::new()
    };
    if ui.get_active().as_str() != id {
        ui.set_browsing(false);
        ui.set_confirm(false);
        ui.set_active(id.into());
    }
    ui.set_control_enter(s.control_enter);
    ui.set_markdown(s.markdown);
    ui.set_reply_preview(s.reply_preview.as_str().into());
    if ui.get_draft().as_str() != s.draft {
        ui.set_draft(s.draft.as_str().into());
    }
    ui.set_read_only_hint(s.read_only_hint.as_str().into());
    ui.set_room_title(s.title.as_str().into());
    ui.set_room_initial(s.initial.as_str().into());
    ui.set_room_avatar_index(s.avatar_index as i32);
    ui.set_room_subtitle(s.subtitle.as_str().into());
    ui.set_writable(s.writable);
    ui.set_channel(s.channel);
    ui.set_owner(s.owner);
    ui.set_history(s.more_history);
    ui.set_selection_count(s.selected.len() as i32);
    ui.set_newer(s.more_newer);
    ui.set_can_go_back(s.can_go_back);
    ui.set_anchor(s.anchor.to_string().into());
    ui.set_anchor_offset(s.anchor_offset);
    ui.set_anchor_revision(s.anchor_revision as i32);
    ui.set_more(s.more_channels);
    let navigating = s.sidebar.iter().any(|r| r.selected);
    update_entries(
        ui.get_rooms(),
        s.sidebar.iter().map(|r| RoomEntry {
            key: r.key.as_str().into(),
            title: r.title.as_str().into(),
            selected: r.selected || (!navigating && r.id > 0 && r.id == s.active),
            detail: r.preview.as_str().into(),
            peer_online: r.peer_online,
            unread: r.unread_label.as_str().into(),
            unread_hint: if r.unread > 0 {
                format!("{} 条未读 ", r.unread).into()
            } else if !r.unread_label.is_empty() {
                "标为未读 ".into()
            } else {
                Default::default()
            },
            initial: r.initial.as_str().into(),
            avatar_index: r.avatar_index as i32,
            time: r.time.as_str().into(),
        }),
    );
    let index = s
        .sidebar
        .iter()
        .position(|r| r.selected || (!navigating && r.id > 0 && r.id == s.active));
    ui.set_selected_index(index.map_or(-1, |i| i as i32));
    update_entries(
        ui.get_messages(),
        s.feed().map(|m| {
            let body = message::styled(m);
            MessageEntry {
                reply_to: m.reply_to.to_string().into(),
                unread: m.id == s.first_unread,
                selected: s.selected.contains(&m.id),
                key: m.id.to_string().into(),
                heading: m.heading.as_str().into(),
                plain: m.body.as_str().into(),
                formatted: body.is_some(),
                body: body.unwrap_or_default(),
                mine: m.mine,
                initial: m.initial.as_str().into(),
                avatar_index: m.avatar_index as i32,
                time: m.stamp().as_ref().into(),
                receipt: match m.receipt {
                    None => DeliveryMark::Hidden,
                    Some(Receipt::Sent) => DeliveryMark::Sent,
                    Some(Receipt::Read) => DeliveryMark::Read,
                },
                day: m.day.as_str().into(),
                attached: m.attached,
                show_avatar: m.show_avatar,
                has_picture: m.picture.is_some(),
                picture_hint: m.picture.map_or("", |status| status.hint()).into(),
                picture: pictures.get(m.id).cloned().unwrap_or_default(),
            }
        }),
    );
    update_entries(
        ui.get_channels(),
        s.channels.iter().map(|c| ChannelEntry {
            key: c.id.to_string().into(),
            title: c.title.as_str().into(),
            selected: c.subscribed,
            detail: c.detail.as_str().into(),
        }),
    );
}

fn apply_theme(ui: &ChatWindow, preference: Preference, dark: bool) {
    let theme = preference.theme(dark);
    let c = &theme.colors;
    let m = &theme.metrics;
    let color = |rgb: Rgb| {
        let [r, g, b] = rgb.channels();
        slint::Color::from_rgb_u8(r, g, b)
    };
    let colors =
        chat_ui_core::theme::Background::ALL.map(|choice| choice.gradient(theme).map(color));
    ui.global::<Appearance>()
        .set_starts(ModelRc::new(VecModel::from(colors.map(|c| c[0]).to_vec())));
    ui.global::<Appearance>()
        .set_ends(ModelRc::new(VecModel::from(colors.map(|c| c[1]).to_vec())));
    ui.global::<Appearance>()
        .set_pattern_opacity(theme.pattern_opacity);
    ui.global::<Appearance>()
        .set_pattern_tile(m.chat.pattern_tile.into());
    ui.global::<Appearance>()
        .set_avatars(ModelRc::new(VecModel::from(
            theme.avatars.map(color).to_vec(),
        )));
    ui.global::<Appearance>()
        .set_title_strip(ModelRc::new(VecModel::from(
            theme
                .title_strip
                .iter()
                .copied()
                .map(color)
                .collect::<Vec<_>>(),
        )));
    ui.global::<Appearance>().set_skin(Skin {
        title_ink: color(theme.title_ink),
        title_height: m.title_bar.height.into(),
        title_left: m.title_bar.margins[0].into(),
        show_title: m.title_bar.show_title,
        center_title: m.title_bar.center_title,
        header_start: color(theme.header[0]),
        header_end: color(theme.header[1]),
        header_height: m.sidebar.header_height().into(),
        tail_width: m.message.tail_width.into(),
        tail_height: m.message.tail_height.into(),
        sender: color(c.message_sender),
        muted: color(c.message_muted),
        read: color(c.read),
        day_pill: color(c.day_pill),
        avatar_text: color(c.avatar_text),
        large: m.font.large.into(),
        avatar_round: f32::from(m.radius.avatar_percent) / 100.,
        avatar_frame: color(c.avatar_frame),
        avatar_border: m.radius.avatar_frame.into(),
        sidebar_width: m.sidebar.width.into(),
        menu_button: m.sidebar.menu_button.into(),
        add_button: m.sidebar.add_button.into(),
        bar_gap: m.sidebar.header_spacing.into(),
        bar_left: m.sidebar.header_margins[0].into(),
        bar_top: m.sidebar.header_margins[1].into(),
        bar_right: m.sidebar.header_margins[2].into(),
        bar_bottom: m.sidebar.header_margins[3].into(),
        room_height: m.conversation.row_height.into(),
        room_hover: color(c.surface),
        room_muted: color(c.text_muted),
        peer_online: color(c.online),
        name_top: m.conversation.name_top.into(),
        preview_top: m.conversation.preview_top.into(),
        unread_height: m.conversation.unread_height.into(),
        unread_padding: m.conversation.unread_padding.into(),
        small: m.font.small.into(),
        room_avatar: m.conversation.avatar.into(),
        room_left: m.conversation.left.into(),
        room_right: m.conversation.right.into(),
        room_gap: (m.conversation.text_left - m.conversation.left - m.conversation.avatar).into(),
        title_avatar: m.chat.title_icon.into(),
        header_gap: m.chat.header_spacing.into(),
        message_avatar: m.message.avatar.into(),
        avatar_skip: m.message.avatar_skip.into(),
        margin: m.message.side_margin.into(),
        message_max: m.message.max_width.into(),
        time_gap: m.message.time_gap.into(),
        name_gap: m.message.name_gap.into(),
        joined: m.message.attached_radius.into(),
        top: m.message.margin_top.into(),
        top_joined: m.message.margin_top_attached.into(),
        bottom: m.message.margin_bottom.into(),
        date_height: m.message.date_height.into(),
        date_top: m.message.date_margin_top.into(),
        date_bottom: m.message.date_margin_bottom.into(),
        canvas: color(c.canvas),
        sidebar: color(c.chat_sidebar),
        panel: color(c.panel),
        hover: color(c.canvas_hover),
        selected: color(c.selected),
        text: color(c.text),
        secondary: color(c.text_secondary),
        link: color(c.link),
        danger: color(c.danger),
        focus: color(c.focus),
        subtle: color(c.subtle),
        accent: color(c.accent),
        on_accent: color(c.on_accent),
        pressed: color(c.accent_pressed),
        accent_hover: color(c.accent_hover),
        incoming: color(c.bubble_in),
        outgoing: color(c.bubble_out),
        family: m.font.families[0].as_str().into(),
        body: m.font.body.into(),
        meta: m.font.meta.into(),
        title: m.font.title.into(),
        display: m.font.display.into(),
        radius: m.radius.medium.into(),
        dialog: m.radius.dialog.into(),
        bubble: m.message.radius.into(),
        pad_x: m.message.padding_horizontal.into(),
        pad_y: m.message.padding_vertical.into(),
        dark: preference.resolve(dark) == Preference::Dark,
    });
}

fn window_events(ui: &ChatWindow) {
    let selected = Preference::load();
    let settings = ui.global::<Appearance>();
    settings.set_labels(ModelRc::new(VecModel::from(
        Preference::ALL.map(|p| p.label().into()).to_vec(),
    )));
    settings.set_index(selected.index() as i32);
    let system_dark = |ui: &ChatWindow| {
        ui.window().with_winit_window(|w| w.theme()) == Some(Some(winit::window::Theme::Dark))
    };
    apply_theme(ui, selected, system_dark(ui));
    let weak = ui.as_weak();
    settings.on_choose(move |index| {
        if let Some(ui) = weak.upgrade()
            && let Some(&mode) = Preference::ALL.get(index as usize)
        {
            apply_theme(&ui, mode, system_dark(&ui));
            if let Err(e) = mode.save() {
                ui.set_notice(format!("无法保存主题：{e}").into());
            }
        }
    });
    let weak = ui.as_weak();
    let mut modifiers = winit::keyboard::ModifiersState::empty();
    ui.window().on_winit_window_event(move |_, event| {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if let Some(ui) = weak.upgrade() {
            match event {
                WindowEvent::ModifiersChanged(m) => modifiers = m.state(),
                WindowEvent::MouseInput { button, state, .. } => {
                    let pick = *button == MouseButton::Right
                        || (*button == MouseButton::Left
                            && (modifiers.control_key()
                                || modifiers.super_key()
                                || modifiers.shift_key()));
                    ui.set_extend_selection(modifiers.shift_key());
                    ui.set_picking(*state == ElementState::Pressed && pick);
                }
                WindowEvent::Focused(false) => {
                    modifiers = winit::keyboard::ModifiersState::empty();
                    ui.set_picking(false);
                }
                _ => {}
            }
        }
        if let winit::event::WindowEvent::ThemeChanged(theme) = event
            && let Some(ui) = weak.upgrade()
            && ui.global::<Appearance>().get_index() == Preference::System.index() as i32
        {
            apply_theme(
                &ui,
                Preference::System,
                *theme == winit::window::Theme::Dark,
            );
        }
        EventResult::Propagate
    });
}

fn main() -> Result<(), slint::PlatformError> {
    chat_ui_core::UiScale::configure_backend("SLINT_SCALE_FACTOR");
    let ui = ChatWindow::new()?;
    ui.set_messages(Rc::new(VecModel::<MessageEntry>::default()).into());
    ui.set_channels(Rc::new(VecModel::<ChannelEntry>::default()).into());
    ui.set_rooms(Rc::new(VecModel::<RoomEntry>::default()).into());
    let chat = Rc::new(RefCell::new(Chat::new()));
    ui.set_server(chat.borrow().state().server.as_str().into());
    ui.set_username(chat.borrow().state().username.as_str().into());
    let pictures = Pictures::default();
    let dispatch = {
        let chat = chat.clone();
        let pictures = pictures.clone();
        let weak = ui.as_weak();
        move |action: Action| {
            let Some(ui) = weak.upgrade() else { return };
            let mut chat = chat.borrow_mut();
            let edit = matches!(action, Action::Edit { .. } | Action::ToolInput { .. });
            chat.dispatch(action);
            if !edit {
                render(&ui, &chat, &pictures);
            }
        }
    };
    macro_rules! bind {
        ($method:ident, || $action:expr) => {{ let send=dispatch.clone(); ui.$method(move || send($action)); }};
        ($method:ident, |$($arg:ident),*| $action:expr) => {{
            let send=dispatch.clone();
            ui.$method(move |$($arg),*| send($action));
        }}
    }
    bind!(on_login, |server, username, password, register, confirm| {
        Action::Login {
            server: server.into(),
            username: username.into(),
            password: password.into(),
            confirmation: register.then(|| confirm.into()),
        }
    });
    bind!(on_filter_rooms, |query| Action::FilterRooms {
        query: query.into()
    });
    bind!(on_advanced_search, || Action::Search);
    bind!(on_toggle_markdown, || Action::Markdown);
    bind!(on_emoji, |text, anchor, cursor| Action::Emoji.at_bytes(
        &text,
        anchor as usize,
        cursor as usize
    ));
    bind!(on_mention, |text, anchor, cursor| Action::Mention.at_bytes(
        &text,
        anchor as usize,
        cursor as usize
    ));
    bind!(on_attach, || Action::Attach);
    bind!(on_capture, || Action::Capture);
    bind!(on_paste_picture, || Action::PastePicture);
    let move_room = dispatch.clone();
    let rooms = chat.clone();
    ui.on_move_room(move |source, target| {
        let Some(id) = source.strip_prefix('r').and_then(|key| key.parse().ok()) else {
            return;
        };
        let Some(folder) = rooms.borrow().state().drop_folder(&target) else {
            return;
        };
        move_room(Action::MoveRoom { id, folder });
    });
    bind!(on_adjacent, |previous| Action::Adjacent { previous });
    bind!(on_sidebar, |key| Action::Sidebar { key: key.into() });
    bind!(on_search_key, |key| Action::SearchKey { key: key.into() });
    bind!(on_open, |id| Action::Open {
        id: id.parse().unwrap_or_default()
    });
    bind!(on_review_link, |id, target| Action::ReviewLink {
        id: id.parse().unwrap_or_default(),
        index: target.parse().unwrap_or(usize::MAX),
    });
    bind!(on_edited, |id, text| Action::Edit {
        id: id.parse().unwrap_or_default(),
        text: text.into()
    });
    let visible_chat = chat.clone();
    let window = ui.as_weak();
    ui.on_visible_message(move |id, message| {
        if let Some(ui) = window.upgrade()
            && ui.get_tool_title().is_empty()
            && ui.window().with_winit_window(|w| w.has_focus()) == Some(true)
            && let (Ok(id), Ok(message)) = (id.parse(), message.parse())
        {
            visible_chat
                .borrow_mut()
                .dispatch(Action::Seen { id, message });
        }
    });
    bind!(on_send, |text| Action::Send { text: text.into() });
    bind!(on_discover, |query| Action::Discover {
        query: query.into()
    });
    bind!(on_create, |title| Action::Create {
        title: title.into()
    });
    bind!(on_subscribe, |id| Action::Subscribe {
        id: id.parse().unwrap_or_default()
    });
    bind!(on_leave, |owner| if owner {
        Action::DeleteChannel
    } else {
        Action::Unsubscribe
    });
    bind!(on_logout, || Action::Logout);
    bind!(on_next, || Action::MoreChannels);
    bind!(on_dismiss, || Action::Dismiss);
    bind!(on_refresh, || Action::Refresh);
    bind!(on_tools, || Action::Tools);
    bind!(on_tool_back, |generation| Action::ToolBack { generation });
    bind!(on_tool_close, |generation| Action::ToolClose { generation });
    let editor = chat.clone();
    let invoke = dispatch.clone();
    ui.on_editor_shortcut(move |key| {
        let (generation, index) = {
            let chat = editor.borrow();
            let page = &chat.state().tools;
            let Some(index) = key.chars().next().and_then(|c| page.shortcut(c)) else {
                return false;
            };
            (page.generation, index)
        };
        invoke(Action::ToolClick { generation, index });
        true
    });
    bind!(on_tool_zoom, |generation, zoom_in| Action::ToolZoom {
        generation,
        zoom_in
    });
    let stroke = RefCell::new((0, Vec::new()));
    let draw = dispatch.clone();
    let window = ui.as_weak();
    let editor = chat.clone();
    ui.on_tool_stroke(move |generation, phase, x, y| {
        let Some(window) = window.upgrade() else {
            return;
        };
        if generation != window.get_tool_generation() {
            return;
        }
        let mut stroke = stroke.borrow_mut();
        match phase {
            0 => *stroke = (generation, vec![[x, y]]),
            1 if stroke.0 == generation && !stroke.1.is_empty() && stroke.1.len() < 8191 => {
                stroke.1.push([x, y]);
                if let Some((w, h, data)) = editor
                    .borrow()
                    .state()
                    .tools
                    .sketch
                    .and_then(|s| s.pixels(&stroke.1))
                {
                    window.set_tool_overlay(slint::Image::from_rgba8(
                        slint::SharedPixelBuffer::clone_from_slice(&data, w, h),
                    ));
                }
            }
            2 if stroke.0 == generation && !stroke.1.is_empty() => {
                window.set_tool_overlay(Default::default());
                stroke.1.push([x, y]);
                draw(Action::ToolStroke {
                    generation,
                    points: std::mem::take(&mut stroke.1),
                });
            }
            _ => {}
        }
    });
    bind!(on_tool_click, |generation, index| Action::ToolClick {
        generation,
        index
    });
    bind!(on_tool_input, |generation, index, text| Action::ToolInput {
        generation,
        index,
        text: text.into()
    });
    bind!(on_older, || Action::History);
    bind!(on_selection_menu, || Action::SelectionMenu);
    bind!(on_pick_message, |message, right, extend| {
        let message = message.parse().unwrap_or_default();
        if right {
            Action::MessageMenu { message }
        } else {
            Action::SelectMessage { message, extend }
        }
    });
    bind!(on_newer_page, || Action::Newer);
    bind!(on_go_back, || Action::GoBack);
    bind!(on_latest, || Action::Latest);
    bind!(on_edit_last, || Action::EditLast);
    bind!(on_quick_reply, |message| Action::QuickReply {
        message: message.parse().unwrap_or_default()
    });
    bind!(on_open_picture, |message| Action::OpenPicture {
        message: message.parse().unwrap_or_default()
    });
    bind!(on_cancel_reply, || Action::ReplyTo { message: 0 });
    bind!(on_escape, || Action::Escape);
    bind!(on_unpin, |message| Action::Unpin {
        message: message.parse().unwrap_or_default()
    });
    bind!(on_locate, |id, message| Action::Locate {
        id: id.parse().unwrap_or_default(),
        message: message.parse().unwrap_or_default()
    });
    let reader = chat.clone();
    ui.on_viewport(move |id, top, offset, bottom| {
        if let (Ok(id), Ok(top), Ok(mut c)) = (id.parse(), top.parse(), reader.try_borrow_mut()) {
            c.dispatch(Action::Viewport {
                id,
                top,
                offset,
                bottom,
            });
        }
    });
    let policy = chat.borrow().close_policy();
    ui.window().on_close_requested(move || {
        if !policy.hide_on_close() {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    ui.show()?;
    window_events(&ui);
    message::bind_selection(&ui, chat.clone());
    let timer = Timer::default();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(120), move || {
        let Some(ui) = weak.upgrade() else { return };
        if chat.borrow_mut().poll() {
            render(&ui, &chat.borrow(), &pictures);
        }
        let action = chat.borrow_mut().window_action();
        match action {
            Some(chat_ui_core::WindowAction::Show(token)) => {
                let _ = ui.show();
                ui.window().set_minimized(false);
                ui.window().with_winit_window(|window| {
                    window.focus_window();
                    if let Some(token) = token {
                        token.activate(window);
                    }
                });
            }
            Some(chat_ui_core::WindowAction::Quit) => {
                let _ = slint::quit_event_loop();
            }
            None => {}
        }
    });
    slint::run_event_loop_until_quit()
}
