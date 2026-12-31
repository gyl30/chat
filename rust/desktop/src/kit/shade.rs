//! 浮层的阴影。iced 的软件渲染重画局部时会把自带的阴影盖到整个浮层上，因此用逐圈的圆角矩形代替。
use super::Ui;
use crate::Action;
use iced::{
    Color, Element, Fill, Length, Rectangle, Vector,
    advanced::{
        Layout, Widget,
        layout::{Limits, Node},
        mouse, renderer,
        widget::Tree,
    },
    border,
    widget::stack,
};

const MAX_RINGS: f32 = 16.;

#[derive(Clone, Copy)]
pub(super) struct Shade {
    pub color: Color,
    /// 向下偏移的距离。
    pub offset: f32,
    pub blur: f32,
    pub radius: f32,
}

impl Shade {
    pub fn behind<'a>(self, content: impl Into<Ui<'a>>) -> Ui<'a> {
        stack![content.into()].push_under(Element::new(self)).into()
    }

    /// 从外到内每一圈的外扩距离和不透明度，叠加后等于平滑衰减的阴影。
    fn rings(self) -> impl Iterator<Item = (f32, f32)> {
        let reach = self.blur + self.offset;
        let count = reach.ceil().clamp(1., MAX_RINGS) as u16;
        let mut covered = 0.;
        (0..=count).map(move |ring| {
            let spread = self.blur - reach * f32::from(ring) / f32::from(count);
            let t = ((spread + self.blur) / (2. * self.blur).max(1.)).clamp(0., 1.);
            let target = self.color.a * (1. - t * t * (3. - 2. * t));
            let alpha = (target - covered) / (1. - covered).max(f32::EPSILON);
            covered = target;
            (spread, alpha)
        })
    }
}

impl Widget<Action, iced::Theme, iced::Renderer> for Shade {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Fill, Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, limits: &Limits) -> Node {
        Node::new(limits.max())
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer;
        let bounds = layout.bounds() + Vector::new(0., self.offset);
        for (spread, alpha) in self.rings() {
            let quad = renderer::Quad {
                bounds: bounds.expand(spread),
                border: border::rounded((self.radius + spread).max(0.)),
                ..renderer::Quad::default()
            };
            renderer.fill_quad(
                quad,
                Color {
                    a: alpha,
                    ..self.color
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_add_up_to_the_shadow_colour() {
        let shade = Shade {
            color: Color::from_rgba(0., 0., 0., 0.4),
            offset: 4.,
            blur: 4.,
            radius: 8.,
        };
        let mut covered = 0.;
        for (spread, alpha) in shade.rings() {
            assert!(alpha >= 0.);
            covered += (1. - covered) * alpha;
            if spread.abs() < 1e-3 {
                assert!((covered - 0.2_f32).abs() < 1e-3);
            }
        }
        assert!((covered - 0.4_f32).abs() < 1e-3);
    }
}
