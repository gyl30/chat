use relm4::gtk::{
    self, Orientation, SizeRequestMode, glib, pango, prelude::*, subclass::prelude::*,
};
use std::cell::{Cell, OnceCell};

/// 正文在某个可用宽度下的排版结果。
#[derive(Clone, Copy)]
struct Fit {
    font: u32,
    limit: i32,
    natural: i32,
    width: i32,
    height: i32,
}

/// 取行数不变时的最小宽度，使折行后的气泡贴合正文。
/// 直接使用排版结果，不经过标签的尺寸协商：后者会为每个候选尺寸反复排版。
fn fit(body: &gtk::Label, limit: i32) -> Fit {
    let layout = body.layout().copy();
    let size = |width: i32| {
        layout.set_width(width.saturating_mul(pango::SCALE).max(-1));
        layout.pixel_size()
    };
    let (natural, mut height) = size(-1);
    let mut width = natural;
    if natural > limit {
        width = limit.max(1);
        height = size(width).1;
        let mut narrow = 0;
        while width - narrow > 1 {
            let middle = narrow + (width - narrow) / 2;
            if size(middle).1 <= height {
                width = middle;
            } else {
                narrow = middle;
            }
        }
    }
    Fit {
        font: body.pango_context().serial(),
        limit: limit.max(width),
        natural,
        width,
        height,
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Content {
        pub body: OnceCell<gtk::Label>,
        pub meta: OnceCell<gtk::Box>,
        fit: Cell<Option<Fit>>,
    }

    impl Content {
        fn fit(&self, limit: i32) -> Fit {
            let body = self.body.get().unwrap();
            let font = body.pango_context().serial();
            if let Some(fit) = self.fit.get()
                && fit.font == font
                && (fit.width..=fit.limit).contains(&limit)
            {
                return fit;
            }
            let fit = fit(body, limit);
            self.fit.set(Some(fit));
            fit
        }

        fn meta(&self, orientation: Orientation) -> i32 {
            self.meta.get().unwrap().measure(orientation, -1).1
        }

        pub fn width(&self, limit: i32) -> i32 {
            let meta = self.meta(Orientation::Horizontal);
            self.fit(limit - meta).width + meta
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Content {
        const NAME: &'static str = "ChatBubbleContent";
        type Type = super::Content;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Content {}

    impl LayoutManagerImpl for Content {
        fn request_mode(&self, _: &gtk::Widget) -> SizeRequestMode {
            SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            _: &gtk::Widget,
            orientation: Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let meta = self.meta(Orientation::Horizontal);
            let limit = if orientation == Orientation::Vertical && for_size >= 0 {
                for_size - meta
            } else {
                i32::MAX
            };
            if orientation == Orientation::Horizontal {
                let natural = match self.fit.get() {
                    Some(fit) if fit.font == self.body.get().unwrap().pango_context().serial() => {
                        fit.natural
                    }
                    _ => self.fit(limit).natural,
                };
                (meta, natural + meta, -1, -1)
            } else {
                let height = self.fit(limit).height.max(self.meta(orientation));
                (height, height, -1, -1)
            }
        }

        fn allocate(&self, _: &gtk::Widget, width: i32, height: i32, _: i32) {
            let meta = self.meta(Orientation::Horizontal);
            let body = self.fit(width - meta).width;
            let place = |x, width| gtk::Allocation::new(x, 0, width, height);
            self.body.get().unwrap().size_allocate(&place(0, body), -1);
            self.meta
                .get()
                .unwrap()
                .size_allocate(&place(body, meta), -1);
        }
    }

    #[derive(Default)]
    pub struct Line {
        pub mine: Cell<bool>,
        pub bubble: OnceCell<gtk::Box>,
        pub content: OnceCell<super::Content>,
        pub avatar: OnceCell<gtk::Label>,
    }

    impl Line {
        fn avatar(&self) -> i32 {
            self.avatar
                .get()
                .map_or(0, |avatar| avatar.measure(Orientation::Horizontal, -1).1)
        }

        fn width(&self, frame: &gtk::Widget, limit: i32) -> i32 {
            let natural = frame.measure(Orientation::Horizontal, -1).1;
            if natural <= limit {
                return natural;
            }
            let bubble = self.bubble.get().unwrap();
            let mut widest = 0;
            let mut fixed = 0;
            let mut child = bubble.first_child();
            while let Some(item) = child {
                let natural = item.measure(Orientation::Horizontal, -1).1;
                widest = widest.max(natural);
                child = item.next_sibling();
                if child.is_some() {
                    fixed = fixed.max(natural);
                }
            }
            let padding = natural - widest;
            let content = self.content.get().unwrap().imp().width(limit - padding);
            (fixed.max(content) + padding).min(limit)
        }

        fn frame(&self, line: &gtk::Widget) -> gtk::Widget {
            let child = if self.mine.get() {
                line.first_child()
            } else {
                line.last_child()
            };
            child.unwrap()
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Line {
        const NAME: &'static str = "ChatBubbleLine";
        type Type = super::Line;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Line {}

    impl LayoutManagerImpl for Line {
        fn request_mode(&self, _: &gtk::Widget) -> SizeRequestMode {
            SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            line: &gtk::Widget,
            orientation: Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let frame = self.frame(line);
            let avatar = self.avatar();
            if orientation == Orientation::Horizontal {
                let (min, natural, _, _) = frame.measure(orientation, -1);
                return (min + avatar, natural + avatar, -1, -1);
            }
            let limit = if for_size < 0 {
                i32::MAX
            } else {
                for_size - avatar
            };
            let height = frame.measure(orientation, self.width(&frame, limit)).0;
            let height = self
                .avatar
                .get()
                .map_or(0, |avatar| avatar.measure(orientation, -1).0)
                .max(height);
            (height, height, -1, -1)
        }

        fn allocate(&self, line: &gtk::Widget, width: i32, height: i32, _: i32) {
            let frame = self.frame(line);
            let avatar = self.avatar();
            let bubble = self.width(&frame, width - avatar);
            let left = if self.mine.get() {
                width - avatar - bubble
            } else {
                avatar
            };
            frame.size_allocate(&gtk::Allocation::new(left, 0, bubble, height), -1);
            if let Some(picture) = self.avatar.get() {
                let left = if self.mine.get() { width - avatar } else { 0 };
                picture.size_allocate(&gtk::Allocation::new(left, 0, avatar, height), -1);
            }
        }
    }
}

glib::wrapper! {
    pub struct Content(ObjectSubclass<imp::Content>) @extends gtk::LayoutManager;
}

glib::wrapper! {
    pub struct Line(ObjectSubclass<imp::Line>) @extends gtk::LayoutManager;
}

/// 在气泡末尾放置正文，时间和回执紧跟其后并贴底。
pub fn content(bubble: &gtk::Box, body: gtk::Label, meta: gtk::Box) -> Content {
    let content = gtk::Box::new(Orientation::Horizontal, 0);
    content.append(&body);
    content.append(&meta);
    let layout: Content = glib::Object::new();
    layout.imp().body.set(body).unwrap();
    layout.imp().meta.set(meta).unwrap();
    content.set_layout_manager(Some(layout.clone()));
    bubble.append(&content);
    layout
}

/// 把气泡和头像排成一行，自己的消息靠右。
pub fn line(
    frame: &impl IsA<gtk::Widget>,
    bubble: gtk::Box,
    content: Content,
    avatar: Option<gtk::Label>,
    mine: bool,
) -> gtk::Box {
    let line = gtk::Box::new(Orientation::Horizontal, 0);
    line.append(frame);
    let layout: Line = glib::Object::new();
    let state = layout.imp();
    if let Some(avatar) = avatar {
        if mine {
            line.append(&avatar);
        } else {
            line.prepend(&avatar);
        }
        state.avatar.set(avatar).unwrap();
    }
    state.mine.set(mine);
    state.bubble.set(bubble).unwrap();
    state.content.set(content).unwrap();
    line.set_layout_manager(Some(layout));
    line
}
