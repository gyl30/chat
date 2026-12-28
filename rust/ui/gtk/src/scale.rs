use chat_ui_core::UiScale;
use relm4::gtk::{self, glib, prelude::*, subclass::prelude::*};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Scaled;

    #[glib::object_subclass]
    impl ObjectSubclass for Scaled {
        const NAME: &'static str = "ChatScaleLayout";
        type Type = super::Scaled;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for Scaled {}

    impl LayoutManagerImpl for Scaled {
        fn measure(
            &self,
            widget: &gtk::Widget,
            orientation: gtk::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let Some(child) = widget.first_child() else {
                return (0, 0, -1, -1);
            };
            let scale = UiScale::factor();
            let limit = if for_size < 0 {
                -1
            } else {
                (for_size as f32 / scale) as i32
            };
            let (min, natural, _, _) = child.measure(orientation, limit);
            (
                (min as f32 * scale).ceil() as i32,
                (natural as f32 * scale).ceil() as i32,
                -1,
                -1,
            )
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, height: i32, _: i32) {
            if let Some(child) = widget.first_child() {
                let scale = UiScale::factor();
                child.allocate(
                    (width as f32 / scale) as i32,
                    (height as f32 / scale) as i32,
                    -1,
                    Some(gtk::gsk::Transform::new().scale(scale, scale)),
                );
            }
        }
    }
}

glib::wrapper! {
    pub struct Scaled(ObjectSubclass<imp::Scaled>) @extends gtk::LayoutManager;
}

pub fn attach(root: &gtk::ApplicationWindow, content: &impl IsA<gtk::Widget>) {
    if UiScale::factor() == 1. {
        root.set_child(Some(content));
    } else {
        let wrapper = gtk::Box::new(gtk::Orientation::Vertical, 0);
        wrapper.append(content);
        wrapper.set_layout_manager(Some(glib::Object::new::<Scaled>()));
        root.set_child(Some(&wrapper));
    }
}
