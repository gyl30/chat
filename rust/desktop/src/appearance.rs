use super::*;
use crate::view::{Ui, heading};
pub use chat_theme::Preference;
use iced::advanced::graphics::text::{
    cosmic_text::{Fallback, FontSystem, PlatformFallback, fontdb::Database},
    font_system,
};
use iced::{
    Center, Color,
    theme::{Base, Mode, Palette, palette},
    widget::{pick_list, row, space},
};
use unicode_script::Script;

/// 第一个已安装的字体。字重取已安装的最接近的一档，同样接近时取较细的，
/// 因为缺少对应字重时 cosmic-text 会换成另一种字体。
fn pick(font: &'static chat_theme::Font, weight: u16) -> iced::Font {
    use iced::font::Weight;
    use std::{collections::HashMap, sync::LazyLock};

    static INSTALLED: LazyLock<HashMap<String, Vec<u16>>> = LazyLock::new(|| {
        let mut installed: HashMap<String, Vec<u16>> = HashMap::new();
        if let Ok(mut fonts) = font_system().write() {
            for face in fonts.raw().db().faces() {
                for (name, _) in &face.families {
                    let weights = installed.entry(name.clone()).or_default();
                    weights.push(face.weight.0);
                }
            }
        }
        installed
    });
    let Some((name, weights)) = font
        .families
        .iter()
        .find_map(|name| Some((name, INSTALLED.get(name)?)))
    else {
        return iced::Font::DEFAULT;
    };
    let nearest = weights
        .iter()
        .min_by_key(|&&installed| (installed.abs_diff(weight), std::cmp::Reverse(installed)));
    iced::Font {
        weight: match nearest {
            Some(..=149) => Weight::Thin,
            Some(150..=249) => Weight::ExtraLight,
            Some(250..=349) => Weight::Light,
            Some(450..=549) => Weight::Medium,
            Some(550..=649) => Weight::Semibold,
            Some(650..=749) => Weight::Bold,
            Some(750..=849) => Weight::ExtraBold,
            Some(850..) => Weight::Black,
            _ => Weight::Normal,
        },
        ..iced::Font::with_name(name)
    }
}

pub fn font(skin: &'static chat_theme::Theme, weight: u16) -> iced::Font {
    pick(&skin.metrics.font, weight)
}

pub fn text_font(font: &'static chat_theme::Font) -> iced::Font {
    pick(font, 400)
}

/// 没有单独指定字体的控件使用的字体。
pub fn default_font() -> iced::Font {
    text_font(&Preference::System.theme(false).metrics.font)
}

/// 正文字体缺字时先找彩色表情。默认顺序会先用到其他字体里的黑白表情。
struct EmojiFirst;

impl Fallback for EmojiFirst {
    fn common_fallback(&self) -> &[&'static str] {
        &[
            "Noto Color Emoji",
            "Noto Sans",
            "DejaVu Sans",
            "FreeSans",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "FreeMono",
            "Noto Sans Symbols",
            "Noto Sans Symbols2",
        ]
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &["Emoji One"]
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        PlatformFallback.script_fallback(script, locale)
    }
}

/// 在创建任何文字之前调整字体库。
pub fn prepare_fonts() {
    let Ok(mut fonts) = font_system().write() else {
        return;
    };
    let fonts = fonts.raw();
    let mut db = fonts.db().clone();
    choose_sans_serif(&mut db);
    allow_upright_italics(&mut db);
    let locale = fonts.locale().to_owned();
    *fonts = FontSystem::new_with_locale_and_db_and_fallback(locale, db, EmojiFirst);
}

/// cosmic-text 默认的无衬线字体常常没有安装，那时数字会显示成表情字体的样子。
fn choose_sans_serif(db: &mut Database) {
    use iced::advanced::graphics::text::cosmic_text::fontdb::Family;

    let installed = |name: &str| {
        db.faces()
            .any(|face| face.families.iter().any(|(family, _)| family == name))
    };
    if installed(db.family_name(&Family::SansSerif)) {
        return;
    }
    let found = ["DejaVu Sans", "Noto Sans", "Noto Sans CJK SC"]
        .into_iter()
        .find(|name| installed(name));
    if let Some(name) = found {
        db.set_sans_serif_family(name);
    }
}

/// cosmic-text 只在带斜体的字体中查找斜体字，而中文字体通常没有斜体。
/// 让这些字体以正体充当斜体，避免显示为方框。
fn allow_upright_italics(db: &mut Database) {
    use iced::advanced::graphics::text::cosmic_text::fontdb::Style;
    use std::collections::HashSet;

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
