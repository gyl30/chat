//! 列表和合并记录中的附件行。
use super::{
    attachment,
    scene::{Scene, area},
};
use crate::{
    Action,
    appearance::rgb,
    files::state::Phase,
    kit::{Kit, icon},
    view::Ui,
};
use iced::{
    Element, Length, Padding, Rectangle, Renderer, Size, Theme,
    advanced::{
        Layout, Widget,
        layout::{Limits, Node},
        mouse, renderer,
        widget::{Tree, tree},
    },
    widget::{container, stack},
};

/// 渲染器只保留文字的弱引用，画好的内容要一直留在控件状态里。
#[derive(Default)]
struct State(Scene);

struct FileRow {
    kit: Kit,
    name: String,
    about: String,
    phase: Phase,
    picture: bool,
}

/// 圆形状态按钮、名称和说明。图片点按后预览，因此没有下载标记。
pub(crate) fn file_row(
    kit: Kit,
    name: String,
    about: String,
    phase: Phase,
    picture: bool,
) -> Ui<'static> {
    let plain = picture && phase == Phase::Idle;
    let glyph = plain.then(|| {
        container(kit.glyph(icon!("image"), 20, rgb(kit.colors().on_accent)))
            .padding(Padding::ZERO.top(17).left(11))
    });
    let row = FileRow {
        kit,
        name,
        about,
        phase,
        picture: plain,
    };
    stack![Element::new(row)].push(glyph).into()
}

impl Widget<Action, Theme, Renderer> for FileRow {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        let height = f32::from(self.kit.metrics().list.file_row_height);
        let width = limits.max().width;
        let mut scene = Scene::default();
        attachment::row(
            self.kit,
            &mut scene,
            area(0., 0., width, height),
            (&self.name, &self.about),
            &self.phase,
            (!self.picture).then(|| attachment::symbol(&self.phase, false)),
        );
        tree.state.downcast_mut::<State>().0 = scene;
        Node::new(Size::new(width, height))
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if let Some(visible) = bounds.intersection(viewport) {
            let State(scene) = tree.state.downcast_ref();
            scene.draw(renderer, bounds, visible, None);
        }
    }
}
