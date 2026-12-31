//! Qt 与 Rust 桌面端共用主题资源。只在首次选用某套主题时解析一次。
mod avatar;
mod background;
pub use avatar::avatar_index;
pub use background::{Background, Pattern, Wallpaper};
pub mod conversation;
mod preference;
mod title;
pub use preference::Preference;
use serde::Deserialize;
use serde_json::Value;
use std::sync::OnceLock;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String")]
pub struct Rgb(pub u32);

impl TryFrom<String> for Rgb {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let hex = value
            .strip_prefix('#')
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("需要 #RRGGBB")?;
        u32::from_str_radix(hex, 16)
            .map(Self)
            .map_err(|_| "无效的颜色值")
    }
}

impl Rgb {
    fn luminance(self) -> f64 {
        let [r, g, b] = self.channels().map(|v| {
            let v = f64::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast(self, other: Self) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    pub fn channels(self) -> [u8; 3] {
        let [_, r, g, b] = self.0.to_be_bytes();
        [r, g, b]
    }
}

#[derive(Deserialize)]
pub struct Colors {
    pub canvas: Rgb,
    pub background_jade_start: Rgb,
    pub background_jade_end: Rgb,
    pub background_sky_start: Rgb,
    pub background_sky_end: Rgb,
    pub background_sand_start: Rgb,
    pub background_sand_end: Rgb,
    pub background_night_start: Rgb,
    pub background_night_end: Rgb,
    pub canvas_hover: Rgb,
    pub panel: Rgb,
    pub surface: Rgb,
    pub chat_sidebar: Rgb,
    pub chat_title_bar: Rgb,
    pub title_bar_icon: Rgb,
    pub toolbar_icon: Rgb,
    pub navigation_icon: Rgb,
    pub subtle: Rgb,
    pub selected: Rgb,
    pub bubble_in: Rgb,
    pub bubble_out: Rgb,
    pub border: Rgb,
    pub input_border: Rgb,
    pub input_hover: Rgb,
    pub focus: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub text_muted: Rgb,
    pub avatar_frame: Rgb,
    pub message_muted: Rgb,
    pub read: Rgb,
    pub message_sender: Rgb,
    pub day_pill: Rgb,
    pub link: Rgb,
    pub accent: Rgb,
    pub on_accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    pub online: Rgb,
    pub danger: Rgb,
    pub danger_hover: Rgb,
    pub danger_soft: Rgb,
    pub avatar_text: Rgb,
    pub highlight: Rgb,
    pub badge_text: Rgb,
}

impl Colors {
    pub fn channel_background(&self, position: usize) -> Rgb {
        const ALPHA: u16 = 20;
        const TINTS: [u32; 7] = [
            0x577fa3, 0x9f7951, 0x52897b, 0x8874a3, 0x788954, 0xa3737c, 0x478997,
        ];
        let base = self.surface.channels();
        let tint = Rgb(TINTS[position % TINTS.len()]).channels();
        let [r, g, b] = std::array::from_fn(|i| {
            let sum = u16::from(base[i]) * (255 - ALPHA) + u16::from(tint[i]) * ALPHA;
            ((sum + 127) / 255) as u8
        });
        Rgb(u32::from_be_bytes([0, r, g, b]))
    }
}

#[derive(Deserialize)]
pub struct Font {
    pub families: Vec<String>,
    pub small: u8,
    pub meta: u8,
    pub body: u8,
    pub title: u8,
    pub large: u8,
    pub display: u8,
    pub emoji: u8,
    pub emoji_family: String,
}

#[derive(Deserialize)]
pub struct Radius {
    pub small: u8,
    pub medium: u8,
    pub large: u8,
    pub avatar_percent: u8,
    pub avatar_frame: u8,
    pub login_avatar: u8,
}

#[derive(Deserialize)]
pub struct Message {
    pub max_width: u16,
    pub avatar: u16,
    pub avatar_skip: u16,
    pub side_margin: u16,
    pub margin_top: u16,
    pub margin_top_attached: u16,
    pub margin_bottom: u16,
    pub attached_radius: u16,
    pub tail_width: u16,
    pub tail_height: u16,
    pub time_gap: u16,
    pub date_height: u16,
    pub date_margin_top: u16,
    pub date_margin_bottom: u16,
    pub radius: u8,
    pub padding_horizontal: u8,
    pub padding_vertical: u8,
    pub name_gap: u8,
}

#[derive(Deserialize)]
pub struct Sidebar {
    pub width: u16,
    pub header_margins: [u16; 4],
    pub header_spacing: u16,
    pub menu_button: u16,
    pub add_button: u16,
}

impl Sidebar {
    pub fn header_height(&self) -> u16 {
        self.menu_button + self.header_margins[1] + self.header_margins[3]
    }
}

#[derive(Deserialize)]
pub struct Conversation {
    pub row_height: u16,
    pub avatar: u16,
    pub left: u16,
    pub right: u16,
    pub text_left: u16,
    pub unread_height: u16,
    pub unread_padding: u16,
    pub unread_gap: u16,
}

#[derive(Deserialize)]
pub struct Chat {
    pub pattern_tile: u16,
    pub title_icon: u16,
    pub title_button: u16,
    pub header_spacing: u16,
    pub search_button: u16,
}

#[derive(Deserialize)]
pub struct Control {
    pub input: u16,
}

#[derive(Deserialize)]
pub struct Compose {
    pub button_width: u16,
    pub button_height: u16,
    pub field_min_height: u16,
    pub rows_margins: [u16; 4],
    pub field_spacing: u16,
    pub rows_spacing: u16,
    pub input_spacing: u16,
}

#[derive(Deserialize)]
pub struct TitleBar {
    pub height: u16,
    pub button_width: u16,
    pub icon: u16,
    pub margins: [u16; 4],
    pub show_title: bool,
    pub center_title: bool,
    pub close_left: bool,
    pub controls_left: bool,
}

#[derive(Deserialize)]
pub struct Window {
    pub login_width: u16,
    pub login_height: u16,
    pub resize_border: u16,
}

#[derive(Deserialize)]
pub struct Auth {
    pub control: u16,
    pub spacing: u16,
    pub avatar: u16,
    pub avatar_gap: u16,
    pub padding: u16,
}

#[derive(Deserialize)]
pub struct Icon {
    pub toolbar: u16,
}

#[derive(Deserialize)]
pub struct Emoji {
    pub margins: [u16; 4],
    pub spacing: u16,
    pub tab_spacing: u16,
    pub tab_height: u16,
    pub button: u16,
    pub grid_spacing: u16,
}

#[derive(Deserialize)]
pub struct Metrics {
    pub emoji: Emoji,
    pub icon: Icon,
    pub title_bar: TitleBar,
    pub window: Window,
    pub auth: Auth,
    pub compose: Compose,
    pub control: Control,
    pub chat: Chat,
    pub conversation: Conversation,
    pub sidebar: Sidebar,
    pub font: Font,
    pub radius: Radius,
    pub message: Message,
}

pub struct Theme {
    pub pattern_opacity: f32,
    pub title_strip: Vec<Rgb>,
    pub title_ink: Rgb,
    pub colors: Colors,
    pub header: [Rgb; 2],
    pub metrics: Metrics,
    pub avatars: [Rgb; AVATAR_COUNT],
}

const AVATAR_COUNT: usize = 6;

pub fn initial(name: &str) -> String {
    name.trim()
        .graphemes(true)
        .next()
        .unwrap_or("?")
        .to_uppercase()
}

fn merge(base: &mut Value, changes: Value) {
    if let Value::Object(fields) = changes {
        for (key, value) in fields {
            merge(&mut base[key], value);
        }
    } else {
        *base = changes;
    }
}

fn parse(source: &str, mode: Preference) -> serde_json::Result<Theme> {
    let mut json: Value = serde_json::from_str(source)?;
    let mut metrics = serde_json::from_str(include_str!("../../../qt/themes/metrics.json"))?;
    if let Some(overrides) = json.get_mut("metrics") {
        merge(&mut metrics, overrides.take());
    }
    let metrics: Metrics = serde_json::from_value(metrics)?;
    let colors: Colors = serde_json::from_value(json["colors"].take())?;
    let mut theme = Theme {
        pattern_opacity: serde_json::from_value(json["opacity"]["background_pattern"].take())?,
        header: match mode {
            Preference::Xp => [Rgb(0xffffff), Rgb(0xece9d8)],
            Preference::Aqua => [Rgb(0xe6e6e6), Rgb(0xcfcfcf)],
            Preference::Platinum => [Rgb(0xeeeeee), Rgb(0xd4d4d4)],
            _ => [colors.chat_title_bar; 2],
        },
        title_strip: title::strip(mode, &colors, metrics.title_bar.height),
        title_ink: match mode {
            Preference::Xp => Rgb(0xffffff),
            Preference::Aqua => Rgb(0x262626),
            Preference::Platinum => Rgb(0),
            _ => colors.text_secondary,
        },
        colors,
        metrics,
        avatars: serde_json::from_value(json["avatars"].take())?,
    };
    // Qt 的经典按钮有额外的 QSS 渐变。纯色控件在对比度不足时改用同一套主题的深色变体。
    let c = &mut theme.colors;
    if c.accent.contrast(c.on_accent) < 4.5 {
        c.accent = c.link;
    }
    if c.accent_hover.contrast(c.on_accent) < 4.5 {
        c.accent_hover = c.accent_pressed;
    }
    if c.danger.contrast(c.panel) < 4.5 {
        c.danger = c.danger_hover;
    }
    if theme
        .avatars
        .iter()
        .any(|bg| bg.contrast(c.avatar_text) < 4.5)
    {
        c.avatar_text = c.text;
    }
    if c.highlight.contrast(c.badge_text) < 4.5 {
        c.highlight = c.accent;
    }
    if c.text_secondary.contrast(c.selected) < 4.5 {
        c.text_secondary = c.message_muted;
    }
    assert!(!theme.metrics.font.families.is_empty());
    Ok(theme)
}

impl Preference {
    pub fn theme(self, system_dark: bool) -> &'static Theme {
        let mode = self.resolve(system_dark);
        macro_rules! embedded {
            ($name:literal) => {{
                static THEME: OnceLock<Theme> = OnceLock::new();
                THEME.get_or_init(|| {
                    parse(
                        include_str!(concat!("../../../qt/themes/", $name, ".json")),
                        mode,
                    )
                    .expect(concat!("无效的 Qt 主题 ", $name))
                })
            }};
        }
        match mode {
            Self::Light => embedded!("daylight"),
            Self::Dark => embedded!("midnight"),
            Self::Xp => embedded!("xp"),
            Self::Aqua => embedded!("aqua"),
            Self::Platinum => embedded!("platinum"),
            Self::System => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_initial_keeps_the_first_grapheme() {
        assert_eq!(initial("  张三"), "张");
        assert_eq!(initial("👩‍💻组"), "👩‍💻");
        assert_eq!(initial("a\u{301}b"), "A\u{301}");
        assert_eq!(initial("  "), "?");
    }

    #[test]
    fn rgb_requires_six_hex_digits() {
        assert_eq!(Rgb::try_from("#0aBcDe".to_owned()), Ok(Rgb(0x0abcde)));
        for invalid in ["#+00000", "#12345", "#1234567", "#12345G", "123456"] {
            assert!(Rgb::try_from(invalid.to_owned()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn avatar_initials_are_readable_on_every_background() {
        for preference in Preference::ALL {
            let theme = preference.theme(false);
            for bg in &theme.avatars {
                assert!(
                    bg.contrast(theme.colors.avatar_text) >= 4.5,
                    "{preference}: {bg:?}"
                );
            }
        }
    }

    #[test]
    fn warnings_and_destructive_buttons_are_readable() {
        for preference in Preference::ALL {
            let c = &preference.theme(false).colors;
            for bg in [c.canvas, c.panel, c.subtle, c.surface] {
                assert!(bg.contrast(c.danger) >= 4.5, "{preference}: {bg:?}");
            }
        }
    }

    #[test]
    fn channel_backgrounds_keep_text_and_links_readable() {
        for preference in Preference::ALL {
            let c = &preference.theme(false).colors;
            for position in 0..7 {
                let bg = c.channel_background(position);
                assert!(bg.contrast(c.text) >= 7.0, "{preference}: {bg:?}");
                assert!(bg.contrast(c.text_secondary) >= 4.5, "{preference}: {bg:?}");
                assert!(bg.contrast(c.link) >= 4.5, "{preference}: {bg:?}");
                assert!(bg.contrast(c.surface) < 1.15, "{preference}: {bg:?}");
            }
        }
    }

    #[test]
    fn qt_themes_are_readable() {
        for preference in Preference::ALL {
            let theme = preference.theme(false);
            let c = &theme.colors;
            for bg in [
                c.canvas,
                c.surface,
                c.panel,
                c.chat_sidebar,
                c.bubble_in,
                c.bubble_out,
                c.selected,
            ] {
                assert!(bg.contrast(c.text) >= 4.5, "{preference}: {bg:?}");
                assert!(bg.contrast(c.text_secondary) >= 4.5, "{preference}: {bg:?}");
            }
            for bg in [c.accent, c.accent_hover, c.accent_pressed] {
                assert!(bg.contrast(c.on_accent) >= 4.5, "{preference}: {bg:?}");
            }
            assert!(c.highlight.contrast(c.badge_text) >= 4.5);
            assert!(!theme.metrics.font.families.is_empty());
            assert!(theme.metrics.message.padding_horizontal > 0);
        }
    }

    #[test]
    fn system_and_manual_modes() {
        for (index, key) in ["system", "light", "dark", "xp", "platinum", "aqua"]
            .iter()
            .enumerate()
        {
            let mode: Preference = serde_json::from_value(Value::from(*key)).unwrap();
            assert_eq!(mode.index(), index);
            assert_eq!(serde_json::to_value(mode).unwrap(), *key);
            assert_eq!(mode.resolve(true) != mode.resolve(false), index == 0);
        }
        assert_eq!(Preference::System.theme(true).colors.canvas, Rgb(0x0e1621));
        assert_eq!(Preference::System.theme(false).metrics.message.radius, 16);
        assert_eq!(Preference::Xp.theme(true).metrics.message.radius, 6);
    }
}
