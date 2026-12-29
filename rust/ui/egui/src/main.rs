mod tools;

use chat_ui_core::theme::{Colors, Preference, Rgb, Theme};
use chat_ui_core::{
    Action, Chat, Message, NativePictures, PICTURE_SIZE, PictureStatus, Receipt,
    SidebarRow as Room, State, WindowAction,
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Frame, Margin, Panel, Rect, RichText, ScrollArea,
    TextEdit, Ui,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// `request_repaint` 会画两帧，非零延迟只画一帧。
const ONCE: Duration = Duration::from_nanos(1);

fn color(rgb: Rgb) -> Color32 {
    let [r, g, b] = rgb.channels();
    Color32::from_rgb(r, g, b)
}

fn configure(ctx: &egui::Context, mode: Preference, reduce: bool) {
    let theme = mode.theme(false);
    let c = &theme.colors;
    let font = &theme.metrics.font;
    let dark = mode == Preference::Dark;
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    ctx.global_style_mut(|style| {
        style.animation_time = if reduce {
            0.
        } else {
            egui::Style::default().animation_time
        };
        style.spacing.item_spacing = egui::vec2(8., 9.);
        style.spacing.button_padding = egui::vec2(12., 7.);
        let v = &mut style.visuals;
        v.panel_fill = color(c.canvas);
        v.window_fill = color(c.panel);
        v.selection.bg_fill = color(c.selected);
        v.text_edit_bg_color = Some(color(c.surface));
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1., color(c.input_border));
        v.widgets.inactive.weak_bg_fill = color(c.subtle);
        v.widgets.hovered.weak_bg_fill = color(c.selected);
        v.widgets.active.weak_bg_fill = color(c.selected);
        v.selection.stroke = egui::Stroke::new(1.5, color(c.focus));
        v.override_text_color = Some(color(c.text));
        v.weak_text_color = Some(color(c.text_secondary));
        for widget in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            widget.corner_radius = theme.metrics.radius.medium.into();
        }
        for (kind, id) in &mut style.text_styles {
            id.size = match kind {
                egui::TextStyle::Small => font.meta,
                egui::TextStyle::Heading => font.display,
                _ => font.body,
            }
            .into();
        }
    });
}

fn fonts(db: &fontdb::Database, theme: &Theme) -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    // 经典主题的西文字体通常不含汉字，保留独立的中文回退字体。
    let cjk = [
        "Noto Sans CJK SC",
        "Microsoft YaHei",
        "PingFang SC",
        "Source Han Sans SC",
        "WenQuanYi Micro Hei",
    ];
    let requested = theme.metrics.font.families.iter().map(String::as_str);
    let mut loaded = Vec::new();
    for name in requested.chain(cjk) {
        let Some(face) = db.query(&fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            ..Default::default()
        }) else {
            continue;
        };
        if !loaded.contains(&face) {
            db.with_face_data(face, |bytes, index| {
                let mut data = egui::FontData::from_owned(bytes.to_vec());
                data.index = index;
                defs.font_data.insert(name.into(), data.into());
                defs.families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(loaded.len(), name.into());
                if cjk.contains(&name) {
                    defs.families
                        .entry(egui::FontFamily::Monospace)
                        .or_default()
                        .push(name.into());
                }
                loaded.push(face);
            });
        }
        if cjk.contains(&name) && loaded.contains(&face) {
            break;
        }
    }
    defs
}

fn surface(fill: Rgb, radius: u8) -> Frame {
    Frame::new()
        .fill(color(fill))
        .inner_margin(16)
        .corner_radius(radius)
}

fn primary<'a>(c: &Colors, label: &'a str) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).color(color(c.on_accent)).strong()).fill(color(c.accent))
}

fn draft_id(s: &State) -> egui::Id {
    egui::Id::new(("draft", s.user, s.active))
}

// 在多行编辑器处理回车前只取出发送按键，保留换行和其他输入事件。
fn consume_send_key(ui: &Ui, input: egui::Id, control_enter: bool) -> bool {
    ui.memory(|m| m.has_focus(input))
        && ui.input_mut(|i| {
            let mut submit = false;
            i.events.retain(|event| {
                if let egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    modifiers: m,
                    repeat,
                    ..
                } = event
                    && !m.shift
                    && !m.alt
                    && !m.mac_cmd
                    && (!control_enter || m.ctrl)
                {
                    submit |= !repeat;
                    return false;
                }
                true
            });
            submit
        })
}

fn submit(response: egui::Response) -> bool {
    response.lost_focus() && response.ctx.input(|i| i.key_pressed(egui::Key::Enter))
}

/// 密码不留撤销记录，否则清空后仍能用撤销键找回。
fn secret(ui: &mut Ui, edit: TextEdit<'_>) -> egui::Response {
    let field = ui.add(edit.password(true));
    if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), field.id) {
        state.clear_undoer();
        state.store(ui.ctx(), field.id);
    }
    field
}

fn title_strip(ui: &mut Ui, theme: &Theme, state: &State) {
    let bar = &theme.metrics.title_bar;
    let font = &theme.metrics.font;
    let size = egui::vec2(ui.available_width(), f32::from(bar.height));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    for (row, &fill) in theme.title_strip.iter().enumerate() {
        let top = rect.left_top() + egui::vec2(0., row as f32);
        ui.painter().rect_filled(
            Rect::from_min_size(top, egui::vec2(size.x, 1.)),
            0,
            color(fill),
        );
    }
    if bar.show_title {
        let (position, align) = if bar.center_title {
            (rect.center(), Align2::CENTER_CENTER)
        } else {
            (
                rect.left_center() + egui::vec2(f32::from(bar.margins[0]), 0.),
                Align2::LEFT_CENTER,
            )
        };
        ui.painter().text(
            position,
            align,
            "Chat",
            FontId::proportional(font.title.into()),
            color(theme.title_ink),
        );
    }
    let layout = egui::Layout::right_to_left(Align::Center);
    let content = rect.shrink2(egui::vec2(
        f32::from(theme.metrics.sidebar.header_margins[2]),
        0.,
    ));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(content).layout(layout));
    let label = |text: &str| {
        RichText::new(text)
            .size(f32::from(font.meta))
            .color(color(theme.title_ink))
    };
    ui.label(label(if state.online { "在线" } else { "重连中" }));
    if !bar.show_title {
        ui.label(label("·"));
        ui.add(egui::Label::new(label(&state.username)).truncate());
    }
}

fn header(
    ui: &mut Ui,
    theme: &Theme,
    margin: Margin,
    height: u16,
    wrap: bool,
    contents: impl FnOnce(&mut Ui),
) {
    let background = ui.painter().add(egui::Shape::Noop);
    let rect = Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| {
            let height = f32::from(height);
            ui.set_min_size(egui::vec2(ui.available_width(), height));
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), height),
                egui::Layout::left_to_right(Align::Center).with_main_wrap(wrap),
                contents,
            );
        })
        .response
        .rect;
    let [start, end] = theme.header.map(color);
    ui.painter()
        .set(background, gradient(rect, [start, start, end, end]));
}

fn gradient(rect: Rect, [tl, tr, br, bl]: [Color32; 4]) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), tl);
    mesh.colored_vertex(rect.right_top(), tr);
    mesh.colored_vertex(rect.right_bottom(), br);
    mesh.colored_vertex(rect.left_bottom(), bl);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

fn wallpaper(ui: &Ui, rect: Rect, pattern: chat_ui_core::theme::Pattern<egui::TextureHandle>) {
    let painter = ui.painter().with_clip_rect(rect);
    let [start, end] = pattern.gradient.map(color);
    let t = rect.width().powi(2) / rect.size().length_sq();
    painter.add(gradient(
        rect,
        [
            start,
            start.lerp_to_gamma(end, t),
            end,
            start.lerp_to_gamma(end, 1. - t),
        ],
    ));
    for (x, y) in pattern.origins(rect.width(), rect.height()) {
        let origin = rect.min + egui::vec2(x, y);
        painter.image(
            pattern.image.id(),
            Rect::from_min_size(origin, egui::Vec2::splat(pattern.size)),
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    }
}

fn avatar(ui: &Ui, theme: &Theme, rect: Rect, initial: &str, index: usize, font_size: u8) {
    let radius = &theme.metrics.radius;
    ui.painter().rect(
        rect,
        (rect.width() * f32::from(radius.avatar_percent) / 100.).round() as u8,
        color(theme.avatars[index]),
        egui::Stroke::new(
            f32::from(radius.avatar_frame),
            color(theme.colors.avatar_frame),
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        FontId::proportional(font_size.into()),
        color(theme.colors.avatar_text),
    );
}

struct DragRoom(i64);

fn room_row(ui: &mut Ui, theme: &Theme, room: &Room, active: bool) -> egui::Response {
    let c = &theme.colors;
    let metrics = &theme.metrics.conversation;
    let font = &theme.metrics.font;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), metrics.row_height.into()),
        if room.key.starts_with('r') {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled(),
            active,
            &room.title,
        )
    });
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    let background = if active {
        c.selected
    } else if response.hovered()
        || (room.key.starts_with(['f', 'r']) && response.dnd_hover_payload::<DragRoom>().is_some())
    {
        c.surface
    } else {
        c.chat_sidebar
    };
    painter.rect_filled(rect, 0, color(background));
    let size = f32::from(metrics.avatar);
    let icon = Rect::from_center_size(
        egui::pos2(
            rect.left() + f32::from(metrics.left) + size / 2.,
            rect.center().y,
        ),
        egui::Vec2::splat(size),
    );
    avatar(ui, theme, icon, &room.initial, room.avatar_index, 17);

    if room.peer_online {
        painter.circle(
            icon.right_bottom() - egui::Vec2::splat(4.),
            5.,
            color(c.online),
            egui::Stroke::new(2., color(background)),
        );
    }
    let right = rect.right() - f32::from(metrics.right);
    let badge_height = f32::from(metrics.unread_height);
    let top = rect.top() + f32::from(metrics.name_top);
    let bottom = rect.top() + f32::from(metrics.preview_top);
    let time = painter.text(
        egui::pos2(right, top),
        Align2::RIGHT_TOP,
        &room.time,
        FontId::proportional(font.small.into()),
        color(c.text_muted),
    );
    let badge_left = if room.unread_label.is_empty() {
        right
    } else {
        let (fill, ink) = if active && ui.visuals().dark_mode {
            (c.text, c.selected)
        } else {
            (c.accent, c.on_accent)
        };
        let count = painter.layout_no_wrap(
            room.unread_label.clone(),
            FontId::proportional(font.small.into()),
            color(ink),
        );
        let width = (count.size().x + 2. * f32::from(metrics.unread_padding)).max(badge_height);
        let badge = Rect::from_min_size(
            egui::pos2(right - width, bottom),
            egui::vec2(width, badge_height),
        );
        painter.rect_filled(badge, badge_height / 2., color(fill));
        painter.galley(badge.center() - count.size() / 2., count, color(ink));
        badge.left()
    };
    let left = rect.left() + f32::from(metrics.text_left);
    let line = |text: RichText, y, end: f32| {
        let width = (end - left - ui.spacing().item_spacing.x).max(0.);
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            width,
            egui::TextStyle::Body,
        );
        painter.galley(egui::pos2(left, y), galley, color(c.text));
    };
    line(
        RichText::new(&room.title)
            .size(f32::from(font.title))
            .strong(),
        top,
        time.left(),
    );
    line(
        RichText::new(&room.preview)
            .size(f32::from(font.meta))
            .color(color(c.text_muted)),
        bottom,
        badge_left,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn bubble_tail(ui: &Ui, theme: &Theme, edge: egui::Pos2, mine: bool, fill: Color32) {
    let m = &theme.metrics.message;
    let direction = if mine { 1. } else { -1. };
    let point = |x: f32, y| edge + egui::vec2(direction * x - 0.5, y - 0.5);
    let tip = point(f32::from(m.tail_width), 0.);
    let curve = |a, b, c| {
        egui::epaint::CubicBezierShape::from_points_stroke(
            [a, b, c, tip],
            false,
            Color32::TRANSPARENT,
            egui::Stroke::NONE,
        )
    };
    let top = curve(
        point(-4., -f32::from(m.tail_height)),
        point(-1.5, -4.5),
        point(0.5, -1.5),
    );
    let bottom = curve(point(-4., -2.), point(-1., -0.3), point(1.5, 0.3));
    let mut mesh = egui::Mesh::default();
    for step in 0..=8 {
        let t = step as f32 / 8.;
        mesh.colored_vertex(top.sample(t), fill);
        mesh.colored_vertex(bottom.sample(t), fill);
        if step > 0 {
            let i = step * 2;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i, i + 1);
        }
    }
    ui.painter().add(mesh);
}

fn message_content(ui: &mut Ui, theme: &Theme, message: &Message, action: &mut Option<Action>) {
    let c = &theme.colors;
    let font = &theme.metrics.font;
    let m = &theme.metrics.message;
    let body_height = (f32::from(font.body) * 1.5).floor();
    let mut text = egui::text::LayoutJob::default();
    let mut links = Vec::new();
    let mut offset = 0;
    for run in &message.rich.runs {
        let style = run.style;
        let mut format = egui::TextFormat {
            line_height: Some(body_height),
            italics: style.italic,
            ..egui::TextFormat::simple(FontId::proportional(font.body.into()), color(c.text))
        };
        if style.code {
            format.font_id = FontId::monospace(font.body.into());
            format.background = color(c.subtle);
        }
        if style.bold {
            format.coords.push(b"wght", 700.);
            format.font_id.size += 1.;
        }
        if style.quote {
            format.color = color(c.text_secondary);
        }
        if style.strike {
            format.strikethrough = egui::Stroke::new(1., format.color);
        }
        let end = offset + run.text.chars().count();
        if let Some(index) = style.link {
            links.push((offset..end, index));
            format.color = color(c.link);
            format.underline = egui::Stroke::new(1., format.color);
        }
        offset = end;
        text.append(&run.text, 0., format);
    }
    text.wrap.max_width = ui.available_width();
    let body = ui.painter().layout_job(text);
    let time = ui.painter().layout_no_wrap(
        message.stamp().into_owned(),
        FontId::proportional(font.small.into()),
        color(c.message_muted),
    );
    let mut meta_width = time.size().x;
    if message.receipt.is_some() {
        if !time.text().is_empty() {
            meta_width += 3.;
        }
        meta_width += 17.;
    }

    let mut size = body.size();
    if meta_width > 0. {
        let last = body.rows.last().map_or(0., |row| row.rect().right());
        let inline = last + f32::from(m.time_gap) + meta_width;
        if inline <= ui.available_width() {
            size.x = size.x.max(inline);
            size.y = size.y.max(time.size().y);
        } else {
            size.x = size.x.max(meta_width);
            size.y += 2. + time.size().y;
        }
    }
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let response = ui.place(
        Rect::from_min_size(rect.min, body.size()),
        egui::Label::new(body.clone())
            .selectable(true)
            .sense(egui::Sense::click_and_drag()),
    );
    if !links.is_empty()
        && let Some(pos) = response.hover_pos()
    {
        let cursor = body.cursor_from_pos(pos - response.rect.min);
        if let Some((_, index)) = links
            .iter()
            .find(|(range, _)| range.contains(&cursor.index.0))
        {
            if response.clicked() {
                *action = Some(Action::ReviewLink {
                    id: message.id,
                    index: *index,
                });
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
    }
    if !time.text().is_empty() {
        let pos = rect.right_bottom() - egui::vec2(meta_width, time.size().y);
        ui.place(
            Rect::from_min_size(pos, time.size()),
            egui::Label::new(time.clone()).selectable(true),
        );
    }
    if let Some(status) = message.receipt {
        let origin = rect.right_bottom() - egui::vec2(17., time.size().y / 2.);
        let ink = match status {
            Receipt::Sent => c.message_muted,
            Receipt::Read => c.read,
        };
        let check = |x| {
            ui.painter().add(egui::Shape::line(
                vec![
                    origin + egui::vec2(x, 0.),
                    origin + egui::vec2(x + 3., 3.),
                    origin + egui::vec2(x + 8., -3.),
                ],
                egui::Stroke::new(1.4, color(ink)),
            ));
        };
        if status == Receipt::Read {
            check(0.);
        }
        check(5.);
    }
}

fn picture(
    ui: &mut Ui,
    theme: &Theme,
    message: i64,
    status: PictureStatus,
    texture: Option<&egui::TextureHandle>,
    action: &mut Option<Action>,
) {
    let c = &theme.colors;
    let size = egui::Vec2::from(PICTURE_SIZE.map(f32::from));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    ui.painter().rect_filled(rect, 4., color(c.subtle));
    if let Some(texture) = texture {
        egui::Image::new((texture.id(), size)).paint_at(ui, rect);
    } else {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            status.hint(),
            FontId::proportional(theme.metrics.font.meta.into()),
            color(c.text_secondary),
        );
    }
    if response.clicked() && ui.input(|i| i.modifiers.is_none()) {
        *action = Some(Action::OpenPicture { message });
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

fn message_row(
    ui: &mut Ui,
    theme: &Theme,
    message: &Message,
    selected: bool,
    texture: Option<&egui::TextureHandle>,
    action: &mut Option<Action>,
) {
    let c = &theme.colors;
    let m = &theme.metrics.message;
    let font = &theme.metrics.font;
    if !message.day.is_empty() {
        ui.add_space(m.date_margin_top.into());
        ui.vertical_centered(|ui| {
            let height = f32::from(m.date_height);
            let label = ui.painter().layout_no_wrap(
                message.day.clone(),
                FontId::proportional(font.meta.into()),
                color(c.message_muted),
            );
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(label.size().x + 24., height),
                egui::Sense::hover(),
            );
            ui.painter()
                .rect_filled(rect, (m.date_height / 2) as u8, color(c.day_pill));
            ui.painter().galley(
                rect.center() - label.size() / 2.,
                label,
                color(c.message_muted),
            );
        });
        ui.add_space(m.date_margin_bottom.into());
    }

    let top = if message.attached {
        m.margin_top_attached
    } else {
        m.margin_top
    };
    ui.add_space(top.into());
    let mut radius = egui::CornerRadius::same(m.radius);
    let (upper, lower) = if message.mine {
        (&mut radius.ne, &mut radius.se)
    } else {
        (&mut radius.nw, &mut radius.sw)
    };
    if message.attached {
        *upper = m.attached_radius as u8;
    }
    if !message.show_avatar {
        *lower = m.attached_radius as u8;
    }
    let align = if message.mine { Align::Max } else { Align::Min };
    let fill = color(if message.mine {
        c.bubble_out
    } else {
        c.bubble_in
    });
    let row = ui
        .with_layout(egui::Layout::top_down(align), |ui| {
            Frame::new()
                .fill(fill)
                .corner_radius(radius)
                .outer_margin(Margin::symmetric((m.side_margin + m.avatar_skip) as i8, 0))
                .inner_margin(Margin::symmetric(
                    m.padding_horizontal as i8,
                    m.padding_vertical as i8,
                ))
                .show(ui, |ui| {
                    let max = f32::from(m.max_width) - 2. * f32::from(m.padding_horizontal);
                    ui.set_max_width(ui.available_width().min(max));
                    if message.show_avatar {
                        ui.set_min_height(f32::from(m.avatar) - 2. * f32::from(m.padding_vertical));
                    }
                    ui.spacing_mut().item_spacing.y = m.name_gap.into();
                    if !message.heading.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&message.heading)
                                    .size(f32::from(font.meta))
                                    .line_height(Some((f32::from(font.body) * 1.4).ceil()))
                                    .strong()
                                    .color(color(c.message_sender)),
                            )
                            .truncate(),
                        );
                    }
                    if let Some(status) = message.picture {
                        picture(ui, theme, message.id, status, texture, action);
                    }
                    message_content(ui, theme, message, action);
                })
                .response
                .rect
        })
        .inner;
    if selected {
        ui.painter().rect_stroke(
            row,
            radius,
            egui::Stroke::new(2., color(c.link)),
            egui::StrokeKind::Inside,
        );
    }
    if ui.rect_contains_pointer(row) {
        ui.input(|input| {
            let message = message.id;
            if input.pointer.secondary_clicked() {
                *action = Some(Action::MessageMenu { message });
            } else if input.modifiers.is_none()
                && input
                    .pointer
                    .button_double_clicked(egui::PointerButton::Primary)
                && action.is_none()
            {
                *action = Some(Action::QuickReply { message });
            } else if input.pointer.primary_clicked()
                && (input.modifiers.command || input.modifiers.ctrl || input.modifiers.shift)
            {
                *action = Some(Action::SelectMessage {
                    message,
                    extend: input.modifiers.shift,
                });
            }
        });
    }
    if message.show_avatar {
        let size = f32::from(m.avatar);
        let inset = f32::from(m.side_margin);
        let x = if message.mine {
            row.right() - inset - size
        } else {
            row.left() + inset
        };
        let edge = if message.mine {
            row.right() - inset - f32::from(m.avatar_skip)
        } else {
            row.left() + inset + f32::from(m.avatar_skip)
        };
        bubble_tail(
            ui,
            theme,
            egui::pos2(edge, row.bottom()),
            message.mine,
            fill,
        );
        let rect = Rect::from_min_size(egui::pos2(x, row.bottom() - size), egui::Vec2::splat(size));
        avatar(ui, theme, rect, &message.initial, message.avatar_index, 13);
    }
    ui.add_space(m.margin_bottom.into());
}

/// 已排版的消息行高。视口外的行只占位，内容或列宽变化后重新测量。
#[derive(Default)]
struct Rows {
    layout: (i64, f32, f32),
    heights: HashMap<i64, (Message, bool, f32)>,
}

impl Rows {
    fn begin(&mut self, layout: (i64, f32, f32), count: usize) {
        if self.layout != layout || self.heights.len() > 2 * count {
            self.heights.clear();
            self.layout = layout;
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        message: &Message,
        first_unread: bool,
        contents: impl FnOnce(&mut Ui),
    ) {
        let top = ui.cursor().top();
        let known = self
            .heights
            .get(&message.id)
            .filter(|(old, unread, _)| *unread == first_unread && old == message)
            .map(|(_, _, height)| *height);
        if let Some(height) = known
            && !ui
                .clip_rect()
                .y_range()
                .intersects(egui::Rangef::new(top, top + height))
        {
            ui.add_space(height);
            return;
        }
        ui.push_id(message.id, contents);
        if known.is_none() {
            let height = ui.cursor().top() - top;
            self.heights
                .insert(message.id, (message.clone(), first_unread, height));
        }
    }
}

#[derive(Default)]
struct View {
    rows: Rows,
    wallpaper: chat_ui_core::theme::Wallpaper<egui::TextureHandle>,
    pictures: NativePictures<egui::TextureHandle>,
    preference: Preference,
    tools: tools::Tools,
    server: String,
    user: String,
    login_username: String,
    password: String,
    confirmation: Option<String>,
    room_filter: String,
    last_search_key: Option<String>,
    paste_chord: bool,
    query: String,
    title: String,
    draft: String,
    browsing: bool,
    confirm: bool,
    active: i64,
    action: Option<Action>,
    login_focused: bool,
    visible: Option<i64>,
    viewport: Option<Action>,
    anchor_revision: u32,
    to_end: bool,
    bottom: bool,
}

impl View {
    fn login(&mut self, ui: &mut Ui, s: &State, theme: &Theme) {
        let c = &theme.colors;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() - 400.).max(0.) / 2.);
            surface(c.panel, theme.metrics.radius.dialog).show(ui, |ui| {
                ui.set_width(330.);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.heading(RichText::new("Chat").size(28.).color(color(c.link)));
                    ui.add_enabled_ui(!s.connecting, |ui| {
                        ui.label("服务器");
                        ui.add(TextEdit::singleline(&mut self.server).desired_width(330.));
                        let password_id = ui.make_persistent_id("login-password");
                        ui.horizontal(|ui| {
                            ui.label("账号");
                            if self.confirmation.is_none() && !s.recent_accounts.is_empty() {
                                ui.menu_button("最近账号", |ui| {
                                    for account in &s.recent_accounts {
                                        if ui.button(account).clicked() {
                                            self.user.clone_from(account);
                                            self.password.clear();
                                            self.login_focused = true;
                                            ui.close();
                                            ui.memory_mut(|m| m.request_focus(password_id));
                                        }
                                    }
                                });
                            }
                        });
                        let username =
                            ui.add(TextEdit::singleline(&mut self.user).desired_width(330.));
                        if !self.login_focused && !s.connecting {
                            username.request_focus();
                            self.login_focused = true;
                        }
                        ui.label("密码");
                        let registering = self.confirmation.is_some();
                        let password = secret(
                            ui,
                            TextEdit::singleline(&mut self.password)
                                .id(password_id)
                                .desired_width(330.)
                                .hint_text(if registering {
                                    "请输入密码"
                                } else {
                                    "已保存会话时可留空"
                                }),
                        );
                        let enter = if let Some(confirm) = &mut self.confirmation {
                            ui.label("确认密码");
                            let field =
                                secret(ui, TextEdit::singleline(confirm).desired_width(330.));
                            if submit(password) {
                                field.request_focus();
                                false
                            } else {
                                let submitted = submit(field.clone());
                                if submitted {
                                    field.request_focus();
                                }
                                submitted
                            }
                        } else {
                            submit(password)
                        };
                        let login = ui
                            .add_sized(
                                [330., 38.],
                                primary(
                                    c,
                                    if s.connecting {
                                        "连接中…"
                                    } else if registering {
                                        "创建账号"
                                    } else {
                                        "登录"
                                    },
                                ),
                            )
                            .clicked();
                        if ui
                            .button(if registering {
                                "返回登录"
                            } else {
                                "注册"
                            })
                            .clicked()
                        {
                            self.password.clear();
                            if registering {
                                self.user = std::mem::take(&mut self.login_username);
                            } else {
                                self.login_username = std::mem::take(&mut self.user);
                            }
                            self.confirmation = (!registering).then(String::new);
                            self.login_focused = false;
                            self.action = Some(Action::Dismiss);
                        } else if enter || login {
                            self.action = Some(Action::Login {
                                server: self.server.clone(),
                                username: self.user.clone(),
                                password: self.password.clone(),
                                confirmation: self.confirmation.clone(),
                            });
                        }
                    });
                    if !s.notice.is_empty() {
                        ui.label(&s.notice);
                    }
                });
            });
        });
    }

    fn account_menu(&mut self, ui: &mut Ui, s: &State, theme: &Theme) {
        ui.strong(&s.username);
        ui.colored_label(
            color(if s.online {
                theme.colors.online
            } else {
                theme.colors.text_secondary
            }),
            if s.online { "在线" } else { "重连中" },
        );
        ui.separator();
        if ui.button("工具").clicked() {
            self.action = Some(Action::Tools);
            ui.close();
        }
        ui.menu_button("外观主题", |ui| {
            for mode in Preference::ALL {
                if ui
                    .selectable_label(self.preference == mode, mode.label())
                    .clicked()
                {
                    self.preference = mode;
                    if let Err(e) = mode.save() {
                        eprintln!("无法保存主题：{e}");
                    }
                    ui.close();
                }
            }
        });
        if ui.button("刷新会话").clicked() {
            self.action = Some(Action::Refresh);
            ui.close();
        }
        if ui.button("退出登录").clicked() {
            self.action = Some(Action::Logout);
            ui.close();
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, s: &State, theme: &Theme, switched: bool) {
        let bar = &theme.metrics.sidebar;
        let [left, top, right, bottom] = bar.header_margins.map(|m| m as i8);
        let title = &theme.metrics.title_bar;
        let extra = if self.browsing || title.show_title {
            0
        } else {
            title.height as i8
        };
        let gap = f32::from(bar.header_spacing);
        let menu = f32::from(bar.menu_button);
        let add = f32::from(bar.add_button);
        ui.spacing_mut().item_spacing.y = 0.;
        header(
            ui,
            theme,
            Margin {
                left,
                top: top + extra / 2,
                right,
                bottom: bottom + extra - extra / 2,
            },
            bar.menu_button,
            false,
            |ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                let icon = |label: &str, edge| {
                    egui::Button::new(
                        RichText::new(label)
                            .size(f32::from(theme.metrics.icon.toolbar).min(21.))
                            .line_height(Some(edge))
                            .color(color(theme.colors.text_secondary)),
                    )
                    .frame_when_inactive(false)
                    .min_size(egui::Vec2::splat(edge))
                };
                let (response, _) =
                    egui::containers::menu::MenuButton::from_button(icon("☰", menu))
                        .ui(ui, |ui| self.account_menu(ui, s, theme));
                response.on_hover_text("主菜单");
                let width = ui.available_width() - add - gap;
                let search = ui.add_sized(
                    [width, menu - 2.],
                    TextEdit::singleline(&mut self.room_filter)
                        .id(egui::Id::new("room-search"))
                        .hint_text("搜索")
                        .vertical_align(Align::Center)
                        .margin(Margin {
                            left: 34,
                            right: 8,
                            top: 2,
                            bottom: 2,
                        }),
                );
                let center = search.rect.left_center() + egui::vec2(14., -1.);
                let stroke = egui::Stroke::new(1.4, color(theme.colors.text_secondary));
                ui.painter().circle_stroke(center, 4.5, stroke);
                ui.painter().line_segment(
                    [center + egui::vec2(3., 3.), center + egui::vec2(7., 7.)],
                    stroke,
                );
                if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.action = Some(Action::SearchKey {
                        key: "enter".into(),
                    });
                }
                if search.changed() {
                    self.action = Some(Action::FilterRooms {
                        query: self.room_filter.clone(),
                    });
                }
                if ui.add(icon("＋", add)).on_hover_text("发现频道").clicked() {
                    self.browsing = true;
                    self.confirm = false;
                    self.action = Some(Action::Discover {
                        query: self.query.clone(),
                    });
                }
            },
        );
        ScrollArea::vertical()
            .id_salt("rooms")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let navigating = s.sidebar.iter().any(|r| r.selected);
                let mut rooms = s.sidebar.iter().peekable();
                if rooms.peek().is_none() {
                    ui.vertical_centered(|ui| {
                        ui.weak(if self.room_filter.trim().is_empty() {
                            "暂无会话，点 + 发现频道"
                        } else {
                            "没有匹配的会话"
                        })
                    });
                }
                for room in rooms {
                    let active = !self.browsing
                        && (room.selected || (!navigating && room.id > 0 && room.id == s.active));
                    let response = room_row(ui, theme, room, active);
                    if (switched && active)
                        || room.selected && self.last_search_key.as_deref() != Some(&room.key)
                    {
                        response.scroll_to_me(None);
                    }
                    if room.key.starts_with('r') {
                        response.dnd_set_drag_payload(DragRoom(room.id));
                    }
                    if let Some(source) = response.dnd_release_payload::<DragRoom>()
                        && source.0 != room.id
                        && let Some(folder) = s.drop_folder(&room.key)
                    {
                        self.action = Some(Action::MoveRoom {
                            id: source.0,
                            folder,
                        });
                    }
                    if response.clicked() {
                        self.browsing = false;
                        self.action = Some(Action::Sidebar {
                            key: room.key.clone(),
                        });
                    }
                }
                self.last_search_key = s.sidebar.iter().find(|r| r.selected).map(|r| r.key.clone());
            });
    }

    fn browse(&mut self, ui: &mut Ui, s: &State, theme: &Theme) {
        let c = &theme.colors;
        ui.horizontal(|ui| {
            if ui.button("返回消息").clicked() {
                self.browsing = false;
            }
            ui.heading("公开频道");
        });
        ui.horizontal(|ui| {
            let enter = submit(ui.add(TextEdit::singleline(&mut self.query).hint_text("搜索频道")));
            if ui.add(primary(c, "搜索")).clicked() || enter {
                self.action = Some(Action::Discover {
                    query: self.query.clone(),
                });
            }
        });
        ui.collapsing("创建频道", |ui| {
            ui.horizontal(|ui| {
                let enter =
                    submit(ui.add(TextEdit::singleline(&mut self.title).hint_text("频道名称")));
                if ui.add(primary(c, "创建")).clicked() || enter {
                    self.action = Some(Action::Create {
                        title: self.title.clone(),
                    });
                }
            });
        });
        ui.label("只有创建者可以发布消息，订阅后可查看全部历史。");
        ScrollArea::vertical().id_salt("directory").show(ui, |ui| {
            for c in &s.channels {
                surface(theme.colors.panel, theme.metrics.radius.dialog).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if ui
                            .add(primary(
                                &theme.colors,
                                if c.subscribed {
                                    "打开"
                                } else {
                                    "订阅并打开"
                                },
                            ))
                            .clicked()
                        {
                            self.action = Some(if c.subscribed {
                                self.browsing = false;
                                Action::Open { id: c.id }
                            } else {
                                Action::Subscribe { id: c.id }
                            });
                        }
                        ui.vertical(|ui| {
                            ui.strong(&c.title);
                            ui.label(&c.detail);
                        });
                    });
                });
            }
            if s.more_channels && ui.button("加载更多").clicked() {
                self.action = Some(Action::MoreChannels);
            }
        });
    }

    fn room(&mut self, ui: &mut Ui, s: &State, theme: &'static Theme) {
        let c = &theme.colors;
        if s.active == 0 {
            ui.centered_and_justified(|ui| ui.heading("选择左侧会话，或订阅一个频道"));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.;
        let left = (theme.metrics.message.side_margin + 2) as i8;
        header(
            ui,
            theme,
            Margin {
                left,
                right: 16,
                ..Margin::ZERO
            },
            theme.metrics.sidebar.header_height(),
            true,
            |ui| {
                ui.spacing_mut().item_spacing.x = theme.metrics.chat.header_spacing.into();
                let size = f32::from(theme.metrics.chat.title_icon);
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
                avatar(ui, theme, rect, &s.initial, s.avatar_index, 13);
                ui.vertical(|ui| {
                    ui.set_max_width(
                        (ui.available_width()
                            - if s.channel { 110. } else { 0. }
                            - if s.selected.is_empty() { 0. } else { 90. }
                            - if s.can_go_back { 80. } else { 0. }
                            - if s.more_newer { 132. } else { 0. })
                        .max(40.),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&s.title)
                                .strong()
                                .size(f32::from(theme.metrics.font.large)),
                        )
                        .truncate(),
                    );
                    if !s.subtitle.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&s.subtitle)
                                    .size(f32::from(theme.metrics.font.meta))
                                    .color(color(c.text_secondary)),
                            )
                            .truncate(),
                        );
                    }
                });
                if !s.selected.is_empty()
                    && ui.button(format!("已选 {} 条", s.selected.len())).clicked()
                {
                    self.action = Some(Action::SelectionMenu);
                }
                if s.can_go_back && ui.button("返回原位").clicked() {
                    self.action = Some(Action::GoBack);
                }
                if s.more_newer {
                    if ui.button("下一页").clicked() {
                        self.action = Some(Action::Newer);
                    }
                    if ui.button("最新").clicked() {
                        self.action = Some(Action::Latest);
                    }
                }
                if s.channel {
                    let verb = if s.owner { "删除频道" } else { "退订" };
                    if self.confirm {
                        ui.label(if s.owner {
                            "确认删除全部历史？无法恢复。"
                        } else {
                            "确认退订此频道？"
                        });
                        if ui.button("取消").clicked() {
                            self.confirm = false;
                        }
                        if ui
                            .button(RichText::new(verb).color(color(c.danger)))
                            .clicked()
                        {
                            self.confirm = false;
                            self.action = Some(if s.owner {
                                Action::DeleteChannel
                            } else {
                                Action::Unsubscribe
                            });
                        }
                    } else if ui.button("频道设置").clicked() {
                        self.confirm = true;
                    }
                }
            },
        );
        if let Some(pin) = &s.pin {
            let message = pin.message;
            ui.add_enabled_ui(s.online, |ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 36.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if pin.can_unpin && ui.button("取消置顶消息").clicked() {
                            self.action = Some(Action::Unpin { message });
                        }
                        let jump = egui::Button::new(&pin.summary).truncate();
                        if ui.add_sized([ui.available_width(), 28.], jump).clicked() {
                            self.action = Some(Action::Locate {
                                id: s.active,
                                message,
                            });
                        }
                    },
                );
            });
        }
        let replying = s.writable && !s.reply_preview.is_empty();
        let composer_height = if replying { 92. } else { 60. };
        if let Some(pattern) = self.wallpaper.pattern(s.background, theme, |w, h, pixels| {
            let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
            ui.ctx()
                .load_texture("chat-background", image, egui::TextureOptions::LINEAR)
        }) {
            let mut rect = ui.available_rect_before_wrap();
            rect.max.y -= composer_height;
            if rect.is_positive() {
                wallpaper(ui, rect, pattern);
            }
        }
        let restore = self.anchor_revision != s.anchor_revision;
        self.anchor_revision = s.anchor_revision;
        // 跳到末尾需要两帧，其间到达的消息会移动末尾，到位之前每帧重新对准。
        let arriving = self.to_end && !restore;
        self.to_end = s.anchor == 0 && (restore || arriving);
        let restore = restore || arriving;
        let mut top = None;
        let mut visible = None;
        let mut offset = 0.;
        let feed = ScrollArea::vertical()
            .id_salt(("history", s.active))
            .stick_to_bottom(!s.more_newer)
            .max_height((ui.available_height() - composer_height).max(50.))
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                offset = viewport.top();
                let viewport = viewport.translate(ui.max_rect().min.to_vec2());
                if s.more_history && ui.button("查看更早消息").clicked() {
                    self.action = Some(Action::History);
                }
                let layout = (s.active, ui.available_width(), ui.pixels_per_point());
                self.rows.begin(layout, s.feed().count());
                for m in s.feed() {
                    let y = ui.cursor().top();
                    let first_unread = s.first_unread == m.id;
                    self.rows.show(ui, m, first_unread, |ui| {
                        if first_unread {
                            ui.vertical_centered(|ui| ui.weak("未读消息"));
                        }
                        if m.reply_to > 0 && ui.small_button("↩ 查看引用").clicked() {
                            self.action = Some(Action::Locate {
                                id: s.active,
                                message: m.reply_to,
                            });
                        }
                        let texture = self.pictures.get(m.id);
                        let selected = s.selected.contains(&m.id);
                        message_row(ui, theme, m, selected, texture, &mut self.action);
                    });
                    let end = ui.cursor().top();
                    if end > viewport.top() && y < viewport.bottom() {
                        top.get_or_insert((m.id, (y - viewport.top()).round() as i32));
                        if end <= viewport.bottom() + 1. {
                            visible = Some(m.id);
                        }
                    }
                    if restore
                        && (m.id == s.anchor
                            || s.anchor == 0 && Some(m.id) == s.feed().last().map(|r| r.id))
                    {
                        let (y, align) = if s.anchor == 0 {
                            (end, egui::Align::Max)
                        } else {
                            (y - s.anchor_offset as f32, egui::Align::Min)
                        };
                        let point = egui::pos2(viewport.left(), y);
                        ui.scroll_to_rect_animation(
                            egui::Rect::from_min_max(point, point),
                            Some(align),
                            egui::style::ScrollAnimation::none(),
                        );
                    }
                }
            });
        let bottom = feed.content_size.y <= feed.state.offset.y + feed.inner_rect.height() + 1.;
        self.to_end &= !(arriving && bottom);
        let following = std::mem::replace(&mut self.bottom, bottom) && bottom;
        // 滚动区域在绘制内容之后才更新位置。跳转和跟随末尾时重新排版本帧，不显示旧位置。
        if restore || feed.state.offset.y != offset {
            if restore || following {
                ui.ctx().request_discard("阅读位置已变化");
            }
            if !ui.ctx().will_discard() {
                ui.ctx().request_repaint_after(ONCE);
            }
        }
        if !restore
            && let Some((top, offset)) = top
            && feed.inner_rect.height() > 0.
        {
            self.viewport = Some(Action::Viewport {
                id: s.active,
                top,
                offset,
                bottom,
            });
            if !self.confirm && ui.input(|i| i.focused) && !egui::Popup::is_any_open(ui.ctx()) {
                self.visible = visible;
            }
        }
        Frame::new()
            .fill(color(c.panel))
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if !s.writable {
                    ui.label(&s.read_only_hint);
                    return;
                }
                if replying {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 28.),
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if ui.button("取消回复").clicked() {
                                self.action = Some(Action::ReplyTo { message: 0 });
                            }
                            ui.add(egui::Label::new(&s.reply_preview).truncate());
                        },
                    );
                }
                ui.horizontal(|ui| {
                    let input = draft_id(s);
                    let submit_key = consume_send_key(ui, input, s.control_enter);
                    let width = (ui.available_width() - 266.).max(100.);
                    ScrollArea::vertical()
                        .id_salt(input.with("scroll"))
                        .max_width(width)
                        .min_scrolled_height(40.)
                        .max_height(40.)
                        .show(ui, |ui| {
                            ui.add_sized(
                                [width, 40.],
                                TextEdit::multiline(&mut self.draft)
                                    .desired_rows(1)
                                    .id(input)
                                    .hint_text(s.composer_hint()),
                            );
                        });
                    for (name, hint, active, action) in [
                        ("MD", "使用 Markdown", s.markdown, Action::Markdown),
                        ("表情", "插入表情", false, Action::Emoji),
                        ("@", "提及成员", false, Action::Mention),
                        ("附件", "文件与语音", false, Action::Attach),
                    ] {
                        if ui
                            .selectable_label(active, name)
                            .on_hover_text(hint)
                            .clicked()
                        {
                            let mut action = action;
                            if matches!(action, Action::Emoji | Action::Mention)
                                && let Some(range) =
                                    egui::text_edit::TextEditState::load(ui.ctx(), input)
                                        .and_then(|s| s.cursor.char_range())
                            {
                                action = action.at_chars(
                                    &self.draft,
                                    range.primary.index.into(),
                                    range.secondary.index.into(),
                                );
                            }
                            self.action = Some(action);
                        }
                    }
                    let send = ui
                        .add_enabled(
                            !self.draft.trim().is_empty(),
                            primary(c, if s.channel { "发布" } else { "发送" }),
                        )
                        .clicked();
                    if (submit_key || send) && !self.draft.trim().is_empty() {
                        self.action = Some(Action::Send {
                            text: self.draft.clone(),
                        });
                        ui.memory_mut(|m| m.request_focus(input));
                    }
                });
            });
    }
}

/// 会话由后台线程定时推进，状态变化后才重绘窗口。
struct Model {
    chat: Chat,
    window: Option<WindowAction>,
    /// 退出请求只出现一次，关闭窗口要到下一帧，其间的轮询会恢复隐藏到托盘。
    quitting: bool,
}

impl Model {
    fn new(chat: Chat) -> Self {
        Self {
            chat,
            window: None,
            quitting: false,
        }
    }

    fn advance(&mut self) -> bool {
        let changed = self.chat.poll();
        #[cfg(target_os = "linux")]
        let changed = self.poll_window() || changed;
        changed
    }

    fn poll_window(&mut self) -> bool {
        let action = self.chat.window_action();
        self.quitting |= action == Some(WindowAction::Quit);
        let requested = action.is_some();
        self.window = action.or(self.window.take());
        requested
    }

    fn hide_on_close(&self) -> bool {
        !self.quitting && self.chat.close_policy().hide_on_close()
    }
}

fn poll(model: &Weak<Mutex<Model>>, repaint: impl Fn()) {
    while let Some(model) = model.upgrade() {
        if model.lock().unwrap().advance() {
            repaint();
        }
        drop(model);
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// 软件渲染等环境不等待垂直同步，动画会占满处理器，因此按屏幕刷新率限制帧率。
/// 间隔短于一次刷新，不会错过正常的垂直同步。
fn pace(last: &mut Instant, frame: &eframe::Frame) {
    let rate = frame
        .winit_window()
        .and_then(|window| window.current_monitor()?.refresh_rate_millihertz())
        .filter(|rate| *rate > 0)
        .unwrap_or(60_000);
    let next = *last + Duration::from_secs(750) / rate;
    std::thread::sleep(next.saturating_duration_since(Instant::now()));
    *last = Instant::now();
}

struct App {
    last_frame: Instant,
    model: Arc<Mutex<Model>>,
    logged_in: bool,
    view: View,
    applied: Option<(Preference, bool)>,
    fonts: fontdb::Database,
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        use egui::ViewportCommand;
        let first = ctx.current_pass_index() == 0;
        if first {
            pace(&mut self.last_frame, frame);
        }
        let mut model = self.model.lock().unwrap();
        // 同一帧重新排版时状态不变，否则又要排一遍。
        if first {
            model.advance();
            // 其他系统的托盘只能由界面线程轮询。
            #[cfg(not(target_os = "linux"))]
            {
                model.poll_window();
                ctx.request_repaint_after(Duration::from_millis(120));
            }
        }
        let state = model.chat.state();
        let was_logged_in = std::mem::replace(&mut self.logged_in, state.user != 0);
        if was_logged_in && !self.logged_in {
            self.view = View {
                preference: self.view.preference,
                server: state.server.clone(),
                user: state.username.clone(),
                ..View::default()
            };
        }
        if ctx.input(|i| i.viewport().close_requested()) && model.hide_on_close() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
        match model.window.take() {
            Some(WindowAction::Show(token)) => {
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
                if let Some(token) = token {
                    token.activate(frame);
                }
            }
            Some(WindowAction::Quit) => ctx.send_viewport_cmd(ViewportCommand::Close),
            None => {}
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        use egui::{Event, Key, Modifiers};

        let chat = &mut self.model.lock().unwrap().chat;
        if chat.state().user == 0
            || !chat.state().tools.title.is_empty()
            || self.view.browsing
            || self.view.confirm
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let paste = Modifiers::CTRL | Modifiers::SHIFT;
        input.events.retain(|event| {
            if matches!(event, Event::Paste(_)) && input.modifiers.matches_exact(paste) {
                return false;
            }
            if let Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } = event
            {
                match (key, pressed) {
                    (Key::V, false) if modifiers.matches_exact(paste) || self.view.paste_chord => {
                        self.view.paste_chord = false;
                        chat.dispatch(Action::PastePicture);
                        return false;
                    }
                    (
                        Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight,
                        false,
                    ) if modifiers.matches_exact(paste) => self.view.paste_chord = true,
                    (_, true) => self.view.paste_chord = false,
                    _ => {}
                }
            }
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            let filter = egui::Id::new("room-search");
            let focused = ctx.memory(|m| m.has_focus(filter));
            let search = |key: &str| Action::SearchKey { key: key.into() };
            let action = match key {
                Key::F if modifiers.matches_exact(Modifiers::CTRL) => {
                    ctx.memory_mut(|m| m.request_focus(filter));
                    self.view.room_filter.clear();
                    Some(search("scope"))
                }
                Key::F if modifiers.matches_exact(Modifiers::CTRL | Modifiers::SHIFT) => {
                    Some(Action::Search)
                }
                Key::F3 if modifiers.is_none() => Some(search("next")),
                Key::F3 if modifiers.matches_exact(Modifiers::SHIFT) => Some(search("previous")),
                Key::ArrowUp if focused && modifiers.is_none() => Some(search("up")),
                Key::ArrowDown if focused && modifiers.is_none() => Some(search("down")),
                Key::ArrowUp
                    if modifiers.is_none()
                        && self.view.draft.is_empty()
                        && ctx.memory(|m| m.has_focus(draft_id(chat.state()))) =>
                {
                    Some(Action::EditLast)
                }
                Key::Escape if modifiers.is_none() => {
                    if focused && !self.view.room_filter.is_empty() {
                        self.view.room_filter.clear();
                        Some(Action::FilterRooms {
                            query: String::new(),
                        })
                    } else {
                        chat.dispatch(if focused {
                            search("escape")
                        } else {
                            Action::Escape
                        });
                        if chat.state().active == 0 {
                            ctx.memory_mut(|m| m.request_focus(filter));
                        }
                        return false;
                    }
                }
                Key::A if modifiers.matches_exact(Modifiers::CTRL | Modifiers::ALT) => {
                    Some(Action::Capture)
                }
                _ => None,
            };
            if let Some(action) = action {
                chat.dispatch(action);
                return false;
            }
            let previous = match key {
                Key::Tab if modifiers.matches_exact(Modifiers::CTRL) => false,
                Key::Tab if modifiers.matches_exact(Modifiers::CTRL | Modifiers::SHIFT) => true,
                Key::ArrowUp | Key::ArrowDown if modifiers.matches_exact(Modifiers::ALT) => {
                    *key == Key::ArrowUp
                }
                _ => return true,
            };
            let old = draft_id(chat.state());
            if chat.dispatch(Action::Adjacent { previous }) && chat.state().writable {
                ctx.memory_mut(|memory| {
                    if memory.has_focus(old) {
                        memory.request_focus(draft_id(chat.state()));
                    }
                });
            }
            false
        });
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let chat = &mut self.model.lock().unwrap().chat;
        let s = chat.state();
        let view = &mut self.view;
        view.pictures.sync(chat, |w, h, pixels| {
            let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], pixels);
            ui.ctx()
                .load_texture("message-picture", image, egui::TextureOptions::LINEAR)
        });
        let mode = view
            .preference
            .resolve(ui.ctx().system_theme() == Some(egui::Theme::Dark));
        if self.applied != Some((mode, s.reduce_motion)) {
            let next = mode.theme(false);
            if self.applied.is_none_or(|(old, _)| {
                old.theme(false).metrics.font.families != next.metrics.font.families
            }) {
                ui.ctx().set_fonts(fonts(&self.fonts, next));
            }
            configure(ui.ctx(), mode, s.reduce_motion);
            self.applied = Some((mode, s.reduce_motion));
            view.rows = Rows::default();
            ui.set_style(ui.ctx().global_style());
            ui.ctx().request_repaint();
        }
        let theme = mode.theme(false);
        let switched = view.active != s.active;
        if switched {
            view.active = s.active;
            view.confirm = false;
            view.browsing = false;
        }
        view.visible = None;
        if s.user > 0 && !s.tools.title.is_empty() {
            for action in view.tools.show(ui, &s.tools, theme) {
                chat.dispatch(action);
                ui.ctx().request_repaint();
            }
            return;
        }
        view.tools = tools::Tools::default();
        if view.draft != s.draft {
            view.draft.clone_from(&s.draft);
        }
        let title = &theme.metrics.title_bar;
        if s.user > 0 {
            if title.show_title && !view.browsing {
                Panel::top("title")
                    .exact_size(f32::from(title.height))
                    .show_separator_line(false)
                    .frame(Frame::new())
                    .show(ui, |ui| title_strip(ui, theme, s));
            }
            Panel::left("sidebar")
                .exact_size(f32::from(theme.metrics.sidebar.width))
                .frame(Frame::new().fill(color(theme.colors.chat_sidebar)))
                .show(ui, |ui| view.sidebar(ui, s, theme, switched));
        }
        egui::CentralPanel::default()
            .frame(if s.user > 0 && !view.browsing {
                Frame::new().fill(color(theme.colors.canvas))
            } else {
                surface(theme.colors.canvas, 0)
            })
            .show(ui, |ui| {
                if s.user == 0 {
                    view.login(ui, s, theme);
                    return;
                }
                if !title.show_title && !view.browsing {
                    ui.spacing_mut().item_spacing.y = 0.;
                    title_strip(ui, theme, s);
                }
                if !s.notice.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&s.notice);
                        if ui.button("关闭").clicked() {
                            view.action = Some(Action::Dismiss);
                        }
                    });
                }
                if view.browsing {
                    view.browse(ui, s, theme)
                } else {
                    view.room(ui, s, theme)
                }
            });
        let id = s.active;
        if view.draft != s.draft {
            chat.dispatch(Action::Edit {
                id,
                text: view.draft.clone(),
            });
        }
        if let Some(viewport) = view.viewport.take() {
            chat.dispatch(viewport);
        }
        if let Some(message) = view.visible {
            chat.dispatch(Action::Seen { id, message });
        }
        if let Some(action) = view.action.take() {
            let login = matches!(action, Action::Login { .. });
            let reply = matches!(action, Action::QuickReply { .. } | Action::ReplyTo { .. });
            let accepted = chat.dispatch(action);
            if reply && accepted {
                ui.memory_mut(|m| m.request_focus(draft_id(chat.state())));
            }
            if login && accepted {
                view.password.clear();
                if let Some(confirm) = &mut view.confirmation {
                    confirm.clear();
                }
            }
            ui.ctx().request_repaint();
        }
    }
}

fn main() -> eframe::Result {
    let scale = chat_ui_core::UiScale::factor();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1080. * scale, 740. * scale])
            .with_min_inner_size([840. * scale, 560. * scale]),
        ..Default::default()
    };
    eframe::run_native(
        "Chat · egui",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_zoom_factor(scale);
            let mut fonts = fontdb::Database::new();
            fonts.load_system_fonts();
            let chat = Chat::new();
            let view = View {
                preference: Preference::load(),
                server: chat.state().server.clone(),
                user: chat.state().username.clone(),
                ..View::default()
            };
            let model = Arc::new(Mutex::new(Model::new(chat)));
            let (session, ctx) = (Arc::downgrade(&model), cc.egui_ctx.clone());
            std::thread::Builder::new()
                .name("chat-poll".into())
                .spawn(move || poll(&session, || ctx.request_repaint_after(ONCE)))?;
            Ok(Box::new(App {
                last_frame: Instant::now(),
                model,
                logged_in: false,
                view,
                applied: None,
                fonts,
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers};

    struct Window {
        ctx: egui::Context,
        view: View,
        state: State,
        time: f64,
        shapes: usize,
        settled: bool,
    }

    impl Window {
        fn new(messages: i64) -> Self {
            let mut window = Self {
                ctx: egui::Context::default(),
                view: View::default(),
                state: State {
                    user: 1,
                    active: 7,
                    online: true,
                    writable: true,
                    ..State::default()
                },
                time: 0.,
                shapes: 0,
                settled: false,
            };
            window.append(1..=messages);
            window
        }

        fn append(&mut self, ids: std::ops::RangeInclusive<i64>) {
            for id in ids {
                let mut message = Message::default();
                message.id = id;
                message.time = "09:30".into();
                message.show_avatar = id % 2 == 0;
                message.reply_to = i64::from(id % 5 == 0);
                if id % 3 == 0 {
                    message.heading = "作者".into();
                }
                if id % 7 == 0 {
                    message.day = "今天".into();
                }
                if id % 11 == 0 {
                    message.picture = Some(PictureStatus::Loading);
                }
                self.state.messages.push(message);
            }
        }

        /// 画一帧，返回首条可见消息、偏移和是否位于末尾。
        fn frame(&mut self, events: Vec<Event>) -> Option<(i64, i32, bool)> {
            self.time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800., 600.),
                )),
                time: Some(self.time),
                events,
                focused: true,
                ..Default::default()
            };
            let theme = Preference::Light.theme(false);
            let (view, state) = (&mut self.view, &self.state);
            let output = self.ctx.run_ui(input, |ui| view.room(ui, state, theme));
            self.shapes = output.shapes.len();
            self.settled = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                > Duration::from_millis(100);
            match self.view.viewport.take() {
                Some(Action::Viewport {
                    top,
                    offset,
                    bottom,
                    ..
                }) => Some((top, offset, bottom)),
                _ => None,
            }
        }

        fn settle(&mut self) -> (i64, i32, bool) {
            for _ in 0..60 {
                let position = self.frame(vec![]);
                if self.settled {
                    return position.expect("没有上报阅读位置");
                }
            }
            panic!("界面一直在重绘");
        }

        fn jump(&mut self, anchor: i64, offset: i32) {
            self.state.anchor = anchor;
            self.state.anchor_offset = offset;
            self.state.anchor_revision += 1;
        }

        fn wheel(&mut self, lines: f32) {
            self.frame(vec![
                Event::PointerMoved(egui::pos2(400., 300.)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0., lines),
                    phase: egui::TouchPhase::Move,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
    }

    #[test]
    fn rows_outside_the_viewport_keep_their_place_without_being_drawn() {
        let mut window = Window::new(300);
        window.frame(vec![]);
        let all = window.shapes;
        assert!(window.settle().2, "打开会话后应位于末尾");
        assert!(window.shapes * 4 < all, "{} / {all}", window.shapes);
        for lines in [3., 40., -8., 200., -5., -400.] {
            window.wheel(lines);
            let position = window.settle();
            window.view.rows = Rows::default();
            assert_eq!(window.settle(), position, "重新排版后位置应不变");
        }
        assert!(window.settle().2);
    }

    #[test]
    fn feed_follows_new_messages_and_keeps_the_reading_position() {
        let mut window = Window::new(200);
        window.settle();
        window.append(201..=203);
        assert!(window.settle().2, "位于末尾时应跟随新消息");
        assert_eq!(window.view.visible, Some(203));

        window.state.messages.drain(..100);
        window.jump(0, 0);
        window.frame(vec![]);
        window.append(204..=205);
        assert!(window.settle().2, "跳到末尾途中到达的消息也要跟随");
        window.state.messages.clear();
        window.append(1..=203);

        window.jump(60, 0);
        let (top, offset, bottom) = window.settle();
        assert_eq!((top, offset, bottom), (60, 0, false));
        window.append(204..=206);
        assert_eq!(window.settle(), (60, 0, false));
        window.state.messages[0].picture = Some(PictureStatus::Loading);
        window.jump(60, 0);
        assert_eq!(window.settle(), (60, 0, false), "上方行高变化后仍能定位");
        window.jump(0, 0);
        assert!(window.settle().2);
        assert_eq!(window.view.visible, Some(206));
    }

    #[test]
    fn an_idle_session_does_not_repaint() {
        let model = Arc::new(Mutex::new(Model::new(Chat::at(String::new()))));
        let session = Arc::downgrade(&model);
        let repaints = std::cell::Cell::new(0);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                drop(model);
            });
            poll(&session, || repaints.set(repaints.get() + 1));
        });
        assert_eq!(repaints.get(), 0);
    }

    #[test]
    fn cleared_password_cannot_be_restored_with_undo() {
        let ctx = egui::Context::default();
        let theme = Preference::Light.theme(false);
        let state = State::default();
        let mut view = View::default();
        let mut time = 0.;
        let mut step = |view: &mut View, events: Vec<Event>| {
            time += 0.3;
            let input = egui::RawInput {
                time: Some(time),
                events,
                focused: true,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| view.login(ui, &state, theme));
        };
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        step(&mut view, vec![]);
        step(&mut view, vec![key(Key::Tab, Modifiers::NONE)]);
        step(&mut view, vec![Event::Text("secret".into())]);
        // egui 在文字停止变化一秒后保存撤销点。
        for _ in 0..8 {
            step(&mut view, vec![]);
        }
        assert_eq!(view.password, "secret");
        view.password.clear();
        step(&mut view, vec![]);
        step(&mut view, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(view.password, "");
    }
}
