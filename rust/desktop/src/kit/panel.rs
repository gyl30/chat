use super::{Kit, Ui, input::hold_keys};
use crate::{Action, App, Panel, appearance::rgb};
use iced::{
    Fill, Point, Rectangle, Size, Task, border,
    widget::{container, mouse_area, opaque, pin, responsive, space, stack},
};

/// 面板相对按钮的位置，数值是两者的间距。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    /// 在按钮上方，右边缘对齐。
    Above(f32),
    /// 在按钮下方，左边缘对齐。
    Below(f32),
}

/// 贴着按钮弹出的面板，点按外部或按 Esc 关闭。
#[derive(Clone, Debug)]
pub struct Floating {
    pub panel: Panel,
    pub anchor: Rectangle,
}

#[derive(Clone, Debug)]
pub enum PanelEvent {
    /// 同一个按钮再次点按时关闭。
    Toggle(Panel, Rectangle),
    /// 保持位置，换成另一个面板，例如切换表情分类。
    Switch(Panel),
    Close,
}

/// 首选位置放不下时翻到另一侧，再收进窗口内。
fn place(anchor: Rectangle, panel: Size, side: Side, window: Size) -> Point {
    let bottom = anchor.y + anchor.height;
    let above = |gap: f32| anchor.y - gap - panel.height;
    let (x, y) = match side {
        Side::Above(gap) if above(gap) >= 0. => (anchor.x + anchor.width - panel.width, above(gap)),
        Side::Above(gap) => (anchor.x + anchor.width - panel.width, bottom + gap),
        Side::Below(gap) if bottom + gap + panel.height <= window.height => {
            (anchor.x, bottom + gap)
        }
        Side::Below(gap) => (anchor.x, above(gap)),
    };
    Point::new(
        x.min(window.width - panel.width).max(0.),
        y.min(window.height - panel.height).max(0.),
    )
}

impl Kit {
    /// 面板外框，`size` 包含一像素描边。
    pub(crate) fn panel_box<'a>(self, content: impl Into<Ui<'a>>, size: Size) -> Ui<'a> {
        let c = self.colors();
        let radius = self.metrics().radius.medium;
        container(content)
            .width(size.width)
            .height(size.height)
            .style(move |_| {
                container::background(rgb(c.surface))
                    .border(border::rounded(radius).width(1).color(rgb(c.border)))
            })
            .into()
    }
}

impl App {
    pub(crate) fn panel_update(&mut self, event: PanelEvent) -> Task<Action> {
        match event {
            PanelEvent::Toggle(panel, anchor) => {
                let open = self.floating.take().is_none();
                self.floating = open.then_some(Floating { panel, anchor });
                return iced::widget::operation::focus("compose");
            }
            PanelEvent::Switch(panel) => {
                if let Some(floating) = &mut self.floating {
                    floating.panel = panel;
                }
            }
            PanelEvent::Close => self.floating = None,
        }
        Task::none()
    }

    /// 打开着的菜单或面板所属的按钮的位置。
    pub(crate) fn opened(&self) -> Option<Rectangle> {
        let menu = self.popup.as_ref().map(super::Popup::anchor);
        menu.or(self.floating.as_ref().map(|open| open.anchor))
    }

    pub(crate) fn panel_layer(&self) -> Option<Ui<'_>> {
        let floating = self.floating.as_ref()?;
        let layer = responsive(move |window| {
            let (view, size, side) = self.panel_view(&floating.panel);
            let at = place(floating.anchor, size, side, window);
            let backdrop = mouse_area(space::horizontal().width(Fill).height(Fill))
                .on_press(Action::Panel(PanelEvent::Close))
                .on_right_press(Action::Panel(PanelEvent::Close));
            stack![opaque(backdrop), pin(opaque(view)).position(at)].into()
        });
        Some(hold_keys(layer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_flip_and_stay_inside_the_window() {
        let window = Size::new(400., 300.);
        let panel = Size::new(200., 150.);
        let button = |x, y| Rectangle::new(Point::new(x, y), Size::new(40., 40.));
        let at = |x, y, side| place(button(x, y), panel, side, window);
        assert_eq!(at(300., 250., Side::Above(6.)), Point::new(140., 94.));
        assert_eq!(at(20., 50., Side::Above(6.)), Point::new(0., 96.));
        assert_eq!(at(20., 50., Side::Below(4.)), Point::new(20., 94.));
        assert_eq!(at(300., 250., Side::Below(4.)), Point::new(200., 96.));
    }
}
