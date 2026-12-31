use super::Ui;
use crate::Action;
use iced::{
    Element, Event, Length, Rectangle, Size, Transformation, Vector,
    advanced::{
        Clipboard, Layout, Renderer as _, Shell, Widget,
        layout::{Limits, Node},
        mouse, overlay, renderer,
        widget::{Operation, Tree},
    },
    window,
};
use std::time::{Duration, Instant};

pub const FAST: u64 = 120;
pub const STANDARD: u64 = 180;
pub const SLOW: u64 = 280;

/// 在 0 和 1 之间过渡的数值。开关状态由目标值决定，绘制时按当前时间取值。
#[derive(Clone, Copy, Debug)]
pub struct Fade {
    from: f32,
    to: f32,
    started: Instant,
    duration: Duration,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            from: 0.,
            to: 0.,
            started: Instant::now(),
            duration: Duration::ZERO,
        }
    }
}

impl Fade {
    /// 已经完全打开。
    pub(crate) fn opened() -> Self {
        Self {
            from: 1.,
            to: 1.,
            ..Self::default()
        }
    }

    /// 从当前值过渡到目标值。时长为 0 时立即完成。
    pub(crate) fn go(&mut self, open: bool, millis: u64) {
        let to = if open { 1. } else { 0. };
        if self.to != to {
            *self = Self {
                from: self.value(),
                to,
                started: Instant::now(),
                duration: Duration::from_millis(millis),
            };
        }
    }

    pub(crate) fn value(self) -> f32 {
        let elapsed = self.started.elapsed().as_secs_f32();
        let total = self.duration.as_secs_f32();
        if elapsed >= total {
            return self.to;
        }
        let rest = 1. - elapsed / total;
        self.from + (self.to - self.from) * (1. - rest * rest * rest)
    }

    pub(crate) fn running(self) -> bool {
        self.started.elapsed() < self.duration
    }

    pub(crate) fn is_open(self) -> bool {
        self.to > 0.
    }

    /// 还需要画在屏幕上：已打开，或正在收起。
    pub(crate) fn visible(self) -> bool {
        self.is_open() || self.running()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// 只负责重画，透明度由内容自己按 `Fade` 计算。
    Fade,
    /// 从左边缘滑入。
    Slide,
    /// 从 96% 放大到原尺寸。
    Zoom,
}

struct Animate<'a> {
    content: Ui<'a>,
    fade: Fade,
    effect: Effect,
}

/// 居中的内容可能落在半个像素上，边线会变模糊。
fn snapped(node: &Node) -> Node {
    let children = node.children().iter().map(|child| {
        let at = child.bounds().position();
        child.clone().move_to((at.x.floor(), at.y.floor()))
    });
    Node::with_children(node.size(), children.collect())
}

/// 过渡期间持续重画内容；收起过程中内容不再响应操作。
pub(crate) fn animate<'a>(content: impl Into<Ui<'a>>, fade: Fade, effect: Effect) -> Ui<'a> {
    Element::new(Animate {
        content: content.into(),
        fade,
        effect,
    })
}

impl Animate<'_> {
    fn transformation(&self, bounds: Rectangle) -> Transformation {
        let value = self.fade.value();
        match self.effect {
            Effect::Slide => Transformation::translate(-bounds.width * (1. - value), 0.),
            Effect::Zoom if self.fade.running() => {
                let scale = 0.96 + 0.04 * value;
                let center = bounds.center();
                Transformation::translate(center.x * (1. - scale), center.y * (1. - scale))
                    * Transformation::scale(scale)
            }
            _ => Transformation::IDENTITY,
        }
    }
}

impl Widget<Action, iced::Theme, iced::Renderer> for Animate<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &Limits) -> Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        if self.effect == Effect::Zoom {
            snapped(&node)
        } else {
            node
        }
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.fade.is_open() {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            );
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        if self.fade.running() {
            shell.request_redraw();
        }
        if self.fade.is_open() || matches!(event, Event::Window(window::Event::RedrawRequested(_)))
        {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if self.fade.value() <= 0. {
            return;
        }
        let draw = |renderer: &mut iced::Renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
        };
        if self.effect == Effect::Fade || !self.fade.running() {
            draw(renderer);
        } else {
            let transformation = self.transformation(layout.bounds());
            renderer.with_transformation(transformation, draw);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if !self.fade.is_open() {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, iced::Theme, iced::Renderer>> {
        if !self.fade.is_open() {
            return None;
        }
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl crate::App {
    pub(super) fn still(&self) -> bool {
        self.reduce_motion || self.system_still
    }

    /// 用户或系统要求减少动态效果时，所有过渡立即完成。
    pub(crate) fn motion(&self, millis: u64) -> u64 {
        if self.still() { 0 } else { millis }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reversed_fade_continues_from_where_it_was() {
        let mut fade = Fade::default();
        assert!(!fade.visible());
        fade.go(true, 0);
        assert_eq!(fade.value(), 1.);
        assert!(!fade.running());
        fade.go(false, 60_000);
        assert!(fade.visible() && !fade.is_open());
        let before = fade.value();
        fade.go(true, 60_000);
        assert!(fade.value() >= before - 0.01);
        fade.go(false, 0);
        assert_eq!(fade.value(), 0.);
        assert!(!fade.visible());
    }
}
