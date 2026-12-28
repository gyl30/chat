use super::*;
use iced::{
    Center, Color, Fill, Font, Padding, border, font,
    widget::{button, container, row, space, text, text_input},
};

pub use crate::appearance::{rgb, skin};
pub const BOLD: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};
pub type Ui<'a> = Element<'a, Action>;

pub fn margins([left, top, right, bottom]: [u16; 4]) -> Padding {
    Padding {
        left: left.into(),
        top: top.into(),
        right: right.into(),
        bottom: bottom.into(),
    }
}

pub fn surface(theme: &Theme) -> Color {
    rgb(skin(theme).colors.surface)
}
pub fn active_bg(theme: &Theme) -> Color {
    rgb(skin(theme).colors.selected)
}
pub fn accent(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(rgb(skin(theme).colors.link)),
    }
}

pub fn panel(color: Color, radius: f32) -> container::Style {
    container::background(color).border(border::rounded(radius))
}

pub fn heading(label: impl Into<String>) -> Ui<'static> {
    text(label.into()).size(18).font(BOLD).into()
}

pub fn secondary(theme: &Theme) -> Color {
    rgb(skin(theme).colors.text_secondary)
}

pub fn hint(label: impl Into<String>) -> Ui<'static> {
    text(label.into())
        .size(13)
        .style(|theme: &Theme| text::Style {
            color: Some(secondary(theme)),
        })
        .into()
}

pub fn btn(label: impl Into<String>, action: Action) -> Ui<'static> {
    button(text(label.into()).size(14))
        .padding([7, 12])
        .on_press(action)
        .into()
}

pub fn link(label: impl Into<String>, action: Action) -> Ui<'static> {
    button(text(label.into()).size(14))
        .padding([6, 9])
        .style(|theme: &Theme, status| {
            let strength = match status {
                button::Status::Hovered => 0.16,
                button::Status::Pressed => 0.24,
                _ => 0.055,
            };
            button::Style {
                background: Some(theme.palette().primary.scale_alpha(strength).into()),
                text_color: if status == button::Status::Active {
                    rgb(skin(theme).colors.link)
                } else {
                    theme.palette().text
                },
                border: border::rounded(skin(theme).metrics.radius.medium),
                ..Default::default()
            }
        })
        .on_press(action)
        .into()
}

pub fn rpc(label: impl Into<String>, method: &'static str, params: Value) -> Ui<'static> {
    link(label, Action::Call(method, params))
}

pub fn danger(label: &'static str, method: &'static str, p: Value) -> Ui<'static> {
    button(text(label).size(14))
        .padding([6, 10])
        .on_press(Action::Confirm(label, method, p))
        .style(button::danger)
        .into()
}

pub fn input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    text_input::Style {
        placeholder: secondary(theme),
        background: surface(theme).into(),
        border: border::rounded(skin(theme).metrics.radius.medium)
            .width(1)
            .color(rgb(match status {
                text_input::Status::Focused { .. } => skin(theme).colors.focus,
                text_input::Status::Hovered => skin(theme).colors.input_hover,
                _ => skin(theme).colors.input_border,
            })),
        ..text_input::default(theme, status)
    }
}

pub fn input<'a>(label: &str, value: &str, field: Field) -> text_input::TextInput<'a, Action> {
    text_input(label, value)
        .style(input_style)
        .padding(9)
        .size(15)
        .on_input(move |value| Action::Input(field, value))
}

pub fn date(timestamp: &Value, pattern: &str) -> String {
    chrono::DateTime::from_timestamp_millis(number(timestamp))
        .map(|t| t.with_timezone(&chrono::Local).format(pattern).to_string())
        .unwrap_or_default()
}

pub fn clip(s: &str, max: usize) -> String {
    let mut it = s.chars();
    let mut short: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        short.push('…')
    }
    short.replace(['\n', '\r'], " ")
}

impl App {
    pub fn view(&self) -> Ui<'_> {
        if let Some(view) = self.capture_view() {
            return view;
        }
        let content = if self.user == 0 {
            self.login()
        } else {
            self.workspace()
        };
        self.frame(content)
    }

    fn workspace(&self) -> Ui<'_> {
        if let Some(view) = self.link_dialog() {
            return view;
        }
        if let Some(view) = self.preview_image() {
            return view;
        }
        let mut main = iced::widget::keyed::Column::new();
        if let Some((label, method, params)) = &self.confirm {
            let (prompt, verb) = self
                .channel_confirmation(method, params)
                .unwrap_or_else(|| (format!("确认{label}？"), "确认"));
            main = main.push(
                "banner",
                container(
                    row![
                        text(prompt).size(15).width(Fill),
                        link("取消", Action::Dismiss),
                        button(verb)
                            .style(button::danger)
                            .on_press(Action::Call(method, params.clone()))
                    ]
                    .align_y(Center)
                    .spacing(8),
                )
                .padding(10)
                .style(|theme| panel(rgb(skin(theme).colors.danger_soft), 0.)),
            );
        } else if !self.info.is_empty() {
            main = main.push(
                "banner",
                container(
                    row![
                        text(&self.info).size(14),
                        space::horizontal(),
                        link("关闭", Action::Dismiss)
                    ]
                    .align_y(Center),
                )
                .padding([4, 18])
                .style(|theme| panel(rgb(skin(theme).colors.selected), 0.)),
            );
        }
        let body = if self.page == Page::Chat {
            self.chat()
        } else {
            self.panels()
        };
        let window = row![
            self.sidebar(),
            container(space::horizontal().width(1).height(Fill))
                .style(|t| container::background(rgb(skin(t).colors.border))),
            main.push("body", body).height(Fill).width(Fill)
        ]
        .height(Fill);
        self.with_sidebar_menu(window.into())
    }
}
