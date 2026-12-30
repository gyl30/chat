use super::*;
use crate::view::{Ui, heading};
pub use chat_theme::Preference;
use iced::{
    Center, Color,
    theme::{Base, Mode, Palette, palette},
    widget::{pick_list, row, space},
};

pub fn text_font(font: &'static chat_theme::Font) -> iced::Font {
    use iced::advanced::graphics::text::font_system;
    use std::{collections::HashSet, sync::LazyLock};

    static INSTALLED: LazyLock<HashSet<String>> = LazyLock::new(|| {
        let Ok(mut fonts) = font_system().write() else {
            return HashSet::new();
        };
        fonts
            .raw()
            .db()
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect()
    });
    font.families
        .iter()
        .find(|name| INSTALLED.contains(*name))
        .map_or(iced::Font::DEFAULT, |name| iced::Font::with_name(name))
}

/// cosmic-text 只在带斜体的字体中查找斜体字，而中文字体通常没有斜体。
/// 让这些字体以正体充当斜体，避免显示为方框。
pub fn allow_upright_italics() {
    use iced::advanced::graphics::text::{cosmic_text::fontdb::Style, font_system};
    use std::collections::HashSet;

    let Ok(mut fonts) = font_system().write() else {
        return;
    };
    let db = fonts.raw().db_mut();
    let slanted: HashSet<String> = db
        .faces()
        .filter(|face| face.style != Style::Normal)
        .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
        .collect();
    let upright: Vec<_> = db
        .faces()
        .filter(|face| !face.families.iter().any(|(name, _)| slanted.contains(name)))
        .cloned()
        .collect();
    for mut face in upright {
        face.style = Style::Italic;
        db.push_face_info(face);
    }
}

pub fn semibold(font: &'static chat_theme::Font) -> iced::Font {
    iced::Font {
        weight: iced::font::Weight::Semibold,
        ..text_font(font)
    }
}

pub fn rgb(value: chat_theme::Rgb) -> Color {
    let [r, g, b] = value.channels();
    Color::from_rgb8(r, g, b)
}

// Iced 的样式回调只收到 Theme，使用创建时传入的唯一名称找回同一套 Qt 参数。
pub fn skin(theme: &Theme) -> &'static chat_theme::Theme {
    Preference::ALL
        .into_iter()
        .find(|p| p.label() == theme.name())
        .unwrap_or(Preference::System)
        .theme(theme.extended_palette().is_dark)
}

impl App {
    pub fn skin(&self) -> &'static chat_theme::Theme {
        self.appearance.theme(self.system_theme == Mode::Dark)
    }

    pub fn mode(&self) -> Preference {
        self.appearance.resolve(self.system_theme == Mode::Dark)
    }

    pub fn theme(&self) -> Theme {
        let mode = self.mode();
        let c = &self.skin().colors;
        Theme::custom_with_fn(
            mode.label(),
            Palette {
                background: rgb(c.canvas),
                text: rgb(c.text),
                primary: rgb(c.accent),
                danger: rgb(c.danger),
                success: rgb(c.online),
                ..if mode == Preference::Dark {
                    Palette::DARK
                } else {
                    Palette::LIGHT
                }
            },
            move |palette| {
                let mut extended = palette::Extended::generate(palette);
                extended.primary.base.text = rgb(c.on_accent);
                extended.primary.strong.color = rgb(c.accent_hover);
                extended.primary.strong.text = rgb(c.on_accent);
                extended.primary.weak.color = rgb(c.selected);
                extended.primary.weak.text = rgb(c.text);
                extended.secondary.base.color = rgb(c.subtle);
                extended.secondary.base.text = rgb(c.text);
                extended.secondary.strong.color = rgb(c.selected);
                extended.secondary.strong.text = rgb(c.text);
                extended
            },
        )
    }

    pub fn appearance_tools(&self) -> Ui<'static> {
        let theme = row![
            heading("外观主题"),
            space::horizontal(),
            pick_list(Preference::ALL, Some(self.appearance), Action::Appearance)
                .text_size(f32::from(self.skin().metrics.font.body))
                .padding(8)
        ]
        .spacing(6)
        .align_y(Center);
        let background = row![
            heading("聊天背景"),
            space::horizontal(),
            pick_list(
                chat_theme::Background::ALL,
                Some(self.background),
                Action::Background
            )
            .text_size(f32::from(self.skin().metrics.font.body))
            .padding(8)
        ]
        .spacing(6)
        .align_y(Center);
        iced::widget::column![theme, background].spacing(8).into()
    }
}
