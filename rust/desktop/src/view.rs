use super::*;
use iced::{
    Color, Fill, Padding, border,
    widget::{container, row, space},
};

pub use crate::appearance::{rgb, skin};
pub type Ui<'a> = Element<'a, Action>;

pub fn margins([left, top, right, bottom]: [u16; 4]) -> Padding {
    Padding {
        left: left.into(),
        top: top.into(),
        right: right.into(),
        bottom: bottom.into(),
    }
}

pub fn panel(color: Color, radius: f32) -> container::Style {
    container::background(color).border(border::rounded(radius))
}

pub fn date(timestamp: &Value, pattern: &str) -> String {
    chrono::DateTime::from_timestamp_millis(number(timestamp))
        .map(|t| t.with_timezone(&chrono::Local).format(pattern).to_string())
        .unwrap_or_default()
}

impl App {
    pub fn view(&self) -> Ui<'_> {
        let content = if self.user == 0 {
            self.with_dialogs(self.login())
        } else {
            self.workspace()
        };
        self.frame(content)
    }

    fn workspace(&self) -> Ui<'_> {
        let divider = self.kit().sidebar_divider();
        let window = row![
            self.sidebar(),
            container(space::horizontal().width(1).height(Fill))
                .style(move |_| container::background(divider)),
            container(self.with_results(self.chat()))
                .width(Fill)
                .height(Fill)
        ]
        .height(Fill);
        self.with_dialogs(self.with_drawer(window.into()))
    }
}
