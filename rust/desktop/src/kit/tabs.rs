//! 弹窗里的标签页，外观对应 Qt 的 QTabBar。
use super::{Face, Kit, Press, Size, Status, press};
use crate::{Action, appearance::rgb, view::Ui};
use iced::{
    Color, Fill, Padding,
    border::Radius,
    widget::{container, row, space, stack},
};

impl Kit {
    pub(crate) fn tabs<'a>(self, tabs: Vec<(&'a str, Action)>, current: usize) -> Ui<'a> {
        let last = tabs.len() - 1;
        row(tabs
            .into_iter()
            .enumerate()
            .map(|(index, (label, action))| {
                self.tab(label, index == current, (index == 0, index == last))
                    .on_press(action)
                    .into()
            }))
        .spacing(self.classic().map_or(0., |skin| skin.tabs.gap))
        .into()
    }

    fn tab<'a>(self, label: &'a str, chosen: bool, (first, last): (bool, bool)) -> Press<'a> {
        let c = self.colors();
        if let Some(skin) = self.classic() {
            let tabs = &skin.tabs;
            let radius = |round| if round { tabs.radius } else { 0. };
            let corners = if tabs.joined {
                Radius::default().left(radius(first)).right(radius(last))
            } else {
                Radius::default().top(tabs.radius)
            };
            return press(container(self.text(label, Size::Body)).padding(tabs.padding)).paint(
                move |status, _| {
                    let plate = match status {
                        _ if chosen => tabs.chosen,
                        Status::Hovered | Status::Pressed => tabs.hovered,
                        _ => tabs.idle,
                    };
                    let face = plate.face(corners);
                    Face {
                        text: face.text.or(Some(rgb(c.text))),
                        ..face
                    }
                },
            );
        }
        let ink = if chosen { c.accent } else { c.text_secondary };
        let line = if chosen {
            rgb(c.accent)
        } else {
            Color::TRANSPARENT
        };
        let label = container(self.tinted(label, Size::Body, ink))
            .padding(Padding::from([8, 14]).bottom(10));
        let line =
            container(space::horizontal().height(2)).style(move |_| container::background(line));
        press(stack![label, container(line).align_bottom(Fill)]).paint(move |status, _| {
            let hovered = matches!(status, Status::Hovered | Status::Pressed) && !chosen;
            Face {
                background: hovered.then(|| rgb(c.canvas_hover).into()),
                ..Face::default()
            }
        })
    }
}
