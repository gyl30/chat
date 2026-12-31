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
        widget::Tree,
    },
    widget::{container, stack},
};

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
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &Limits) -> Node {
        let height = f32::from(self.kit.metrics().list.file_row_height);
        Node::new(Size::new(limits.max().width, height))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let mut scene = Scene::default();
        let row = area(0., 0., bounds.width, bounds.height);
        let mark = (!self.picture).then(|| attachment::symbol(&self.phase, false));
        attachment::row(
            self.kit,
            &mut scene,
            row,
            (&self.name, &self.about),
            &self.phase,
            mark,
        );
        scene.draw(renderer, bounds, visible);
    }
}
