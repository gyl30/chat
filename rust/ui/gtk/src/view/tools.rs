use super::{Event, Events, button, clear, display_text, label, scroll};
use chat_ui_core::{ToolKind, ToolPage};
use relm4::gtk::{
    self,
    Orientation::{Horizontal, Vertical},
    glib, pango,
    prelude::*,
};
use std::{cell::Cell, rc::Rc};

enum Input {
    Line(gtk::Entry),
    Text(gtk::TextView),
}

impl Input {
    fn text(&self) -> String {
        match self {
            Self::Line(entry) => entry.text().into(),
            Self::Text(view) => {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                buffer.text(&start, &end, true).into()
            }
        }
    }
}

pub struct Panel {
    page: gtk::Box,
    back: gtk::Button,
    title: gtk::Label,
    busy: gtk::Label,
    error: gtk::Label,
    rows: gtk::Box,
    viewport: gtk::ScrolledWindow,
    generation: Rc<Cell<Option<i32>>>,
    fields: Vec<(i32, Input)>,
    shortcuts: Rc<std::cell::RefCell<Vec<(char, i32)>>>,
}

fn paragraph(text: &str, class: &str) -> gtk::Label {
    let caption = gtk::Label::builder()
        .label(display_text(text))
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .xalign(0.)
        .build();
    caption.add_css_class(class);
    caption
}

impl Panel {
    pub fn new(parent: &gtk::Box, events: &Events) -> Self {
        let page = gtk::Box::new(Vertical, 12);
        page.add_css_class("directory");
        page.set_visible(false);
        parent.append(&page);
        let generation = Rc::new(Cell::new(None));
        let header = gtk::Box::new(Horizontal, 12);
        let navigation = |caption: &str, action: fn(i32) -> Event| {
            let item = gtk::Button::with_label(caption);
            let events = events.clone();
            let generation = generation.clone();
            item.connect_clicked(move |_| {
                if let Some(id) = generation.get() {
                    events.emit(action(id));
                }
            });
            item
        };
        let back = navigation("返回", Event::ToolBack);
        header.append(&back);
        let title = label("", "heading");
        title.set_hexpand(true);
        header.append(&title);
        let busy = label("处理中…", "meta");
        header.append(&busy);
        header.append(&navigation("关闭", Event::ToolClose));
        page.append(&header);
        let error = paragraph("", "danger");
        error.set_lines(4);
        error.set_ellipsize(pango::EllipsizeMode::End);
        page.append(&error);
        let rows = gtk::Box::new(Vertical, 10);
        let viewport = scroll(&rows);
        page.append(&viewport);

        let keys = gtk::EventControllerKey::new();
        let current = generation.clone();
        let events = events.clone();
        let shortcuts = Rc::new(std::cell::RefCell::new(Vec::<(char, i32)>::new()));
        let actions = shortcuts.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            if modifiers == gtk::gdk::ModifierType::CONTROL_MASK
                && let (Some(generation), Some(c)) = (current.get(), key.to_unicode())
                && let Some(&(_, index)) = actions
                    .borrow()
                    .iter()
                    .find(|(k, _)| *k == c.to_ascii_lowercase())
            {
                events.emit(Event::ToolClick { generation, index });
                return glib::Propagation::Stop;
            }
            if key == gtk::gdk::Key::Escape
                && let Some(id) = current.get()
            {
                events.emit(Event::ToolBack(id));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        page.add_controller(keys);
        Self {
            page,
            back,
            title,
            busy,
            error,
            rows,
            viewport,
            generation,
            fields: Vec::new(),
            shortcuts,
        }
    }

    pub fn input(&self, generation: i32, index: i32) -> Option<String> {
        if self.generation.get() != Some(generation) {
            return None;
        }
        self.fields
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, input)| input.text())
    }

    pub fn render(&mut self, page: &ToolPage, events: &Events) {
        let next = (!page.title.is_empty()).then_some(page.generation);
        let previous = self.generation.replace(next);
        if previous != next {
            if previous.is_some() {
                self.back.grab_focus();
            }
            self.fields.clear();
            *self.shortcuts.borrow_mut() = page
                .rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| row.shortcut.map(|c| (c, index as i32)))
                .collect();
            clear(&self.rows);
            self.page.set_visible(next.is_some());
        }
        let Some(generation) = next else { return };
        self.title.set_text(&display_text(&page.title));
        self.error.set_text(&display_text(&page.error));
        self.error.set_visible(!page.error.is_empty());
        if previous == next {
            self.set_busy(page.busy);
            return;
        }
        for (index, row) in page.rows.iter().enumerate() {
            let index = index as i32;
            let body = gtk::Box::new(Vertical, 4);
            let caption = paragraph(&row.label, "strong");
            body.append(&caption);
            match row.kind {
                ToolKind::Field | ToolKind::Secret => {
                    let entry = gtk::Entry::new();
                    if row.kind == ToolKind::Secret {
                        entry.set_visibility(false);
                        entry.set_input_purpose(gtk::InputPurpose::Password);
                    }
                    entry.set_text(&display_text(&row.detail));
                    caption.set_mnemonic_widget(Some(&entry));
                    let events = events.clone();
                    entry.connect_changed(move |_| {
                        events.emit(Event::ToolInput { generation, index })
                    });
                    body.append(&entry);
                    self.fields.push((index, Input::Line(entry)));
                }
                ToolKind::Text => {
                    let view = gtk::TextView::builder()
                        .wrap_mode(gtk::WrapMode::WordChar)
                        .accepts_tab(false)
                        .left_margin(10)
                        .right_margin(10)
                        .top_margin(6)
                        .bottom_margin(6)
                        .build();
                    view.add_css_class("composer");
                    view.buffer().set_text(&display_text(&row.detail));
                    caption.set_mnemonic_widget(Some(&view));
                    let events = events.clone();
                    view.buffer().connect_changed(move |_| {
                        events.emit(Event::ToolInput { generation, index })
                    });
                    let frame = gtk::ScrolledWindow::builder()
                        .hscrollbar_policy(gtk::PolicyType::Never)
                        .min_content_height(120)
                        .child(&view)
                        .build();
                    body.append(&frame);
                    self.fields.push((index, Input::Text(view)));
                }
                ToolKind::Image | ToolKind::Canvas => {
                    if let Some((width, height, rgba)) = chat_ui_core::image_pixels(&row.detail) {
                        let pixels = glib::Bytes::from_owned(rgba);
                        let image = gtk::gdk::MemoryTexture::new(
                            width as i32,
                            height as i32,
                            gtk::gdk::MemoryFormat::R8g8b8a8,
                            &pixels,
                            width as usize * 4,
                        );
                        let picture = gtk::Picture::for_paintable(&image);
                        picture.set_halign(gtk::Align::Start);
                        picture.set_valign(gtk::Align::Start);
                        picture.set_size_request(width as i32, height as i32);
                        if row.kind == ToolKind::Canvas
                            && let Some(sketch) = page.sketch
                        {
                            body.append(&bind_canvas(&picture, events.clone(), generation, sketch));
                        } else {
                            if row.kind == ToolKind::Canvas {
                                bind_preview(&picture, events, generation);
                            }
                            body.append(&picture);
                        }
                    }
                }
                _ if !row.detail.is_empty() => {
                    let detail = paragraph(&row.detail, "meta");
                    detail.set_selectable(row.kind == ToolKind::Note);
                    body.append(&detail);
                }
                _ => {}
            }
            if matches!(row.kind, ToolKind::Button | ToolKind::Danger) {
                let item = button("", events, Event::ToolClick { generation, index });
                if row.kind == ToolKind::Danger {
                    item.add_css_class("danger");
                }
                item.set_child(Some(&body));
                self.rows.append(&item);
            } else {
                self.rows.append(&body);
            }
        }
        self.set_busy(page.busy);
        self.back.grab_focus();
        self.viewport.vadjustment().set_value(0.);
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set_visible(busy);
        for (_, input) in &self.fields {
            match input {
                Input::Line(entry) => entry.set_editable(!busy),
                Input::Text(view) => view.set_editable(!busy),
            }
        }
        let mut row = self.rows.first_child();
        while let Some(widget) = row {
            if widget.is::<gtk::Button>() {
                widget.set_sensitive(!busy);
            }
            row = widget.next_sibling();
        }
    }
}

fn bind_preview(picture: &gtk::Picture, events: &Events, generation: i32) {
    picture.set_cursor_from_name(Some("grab"));
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    let zoom = events.clone();
    scroll.connect_scroll(move |_, _, dy| {
        if dy == 0. {
            return glib::Propagation::Proceed;
        }
        zoom.emit(Event::ToolZoom {
            generation,
            zoom_in: dy < 0.,
        });
        glib::Propagation::Stop
    });
    picture.add_controller(scroll);

    let drag = gtk::GestureDrag::new();
    let pan = events.clone();
    drag.connect_drag_begin(|gesture, _, _| {
        if let Some(widget) = gesture.widget() {
            widget.set_cursor_from_name(Some("grabbing"));
        }
    });
    drag.connect_drag_end(move |gesture, dx, dy| {
        if let Some(widget) = gesture.widget() {
            widget.set_cursor_from_name(Some("grab"));
        }
        if (dx != 0. || dy != 0.)
            && let Some((x, y)) = gesture.start_point()
        {
            pan.emit(Event::ToolStroke(
                generation,
                vec![[x as f32, y as f32], [(x + dx) as f32, (y + dy) as f32]],
            ));
        }
    });
    picture.add_controller(drag);
}

fn bind_canvas(
    picture: &gtk::Picture,
    events: Events,
    generation: i32,
    sketch: chat_ui_core::Sketch,
) -> gtk::Overlay {
    let layers = gtk::Overlay::new();
    layers.set_halign(gtk::Align::Start);
    layers.set_child(Some(picture));
    let overlay = gtk::Picture::new();
    overlay.set_can_target(false);
    layers.add_overlay(&overlay);
    let ink = overlay.clone();
    let points = Rc::new(std::cell::RefCell::new(Vec::new()));
    let drag = gtk::GestureDrag::new();
    let start = points.clone();
    drag.connect_drag_begin(move |_, x, y| {
        *start.borrow_mut() = vec![[x as f32, y as f32]];
    });
    let path = points.clone();
    drag.connect_drag_update(move |_, dx, dy| {
        let mut points = path.borrow_mut();
        if let Some([x, y]) = points.first().copied()
            && points.len() < 8191
        {
            points.push([x + dx as f32, y + dy as f32]);
            if let Some((w, h, rgba)) = sketch.pixels(&points) {
                let pixels = glib::Bytes::from_owned(rgba);
                let image = gtk::gdk::MemoryTexture::new(
                    w as i32,
                    h as i32,
                    gtk::gdk::MemoryFormat::R8g8b8a8,
                    &pixels,
                    w as usize * 4,
                );
                ink.set_paintable(Some(&image));
            }
        }
    });
    drag.connect_drag_end(move |_, dx, dy| {
        overlay.set_paintable(gtk::gdk::Paintable::NONE);
        let mut points = points.take();
        if let Some([x, y]) = points.first().copied() {
            points.push([x + dx as f32, y + dy as f32]);
            events.emit(Event::ToolStroke(generation, points));
        }
    });
    picture.set_cursor_from_name(Some("crosshair"));
    picture.add_controller(drag);
    layers
}
