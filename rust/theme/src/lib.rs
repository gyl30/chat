//! Qt 与 Rust 桌面端共用主题资源。只在首次选用某套主题时解析一次。
mod avatar;
mod background;
pub use avatar::avatar_index;
pub use background::{Background, Pattern, Wallpaper};
pub mod conversation;
mod icon;
pub use icon::icon_pixels;
mod preference;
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
    pub fn channels(self) -> [u8; 3] {
        let [_, r, g, b] = self.0.to_be_bytes();
        [r, g, b]
    }
}

#[derive(Deserialize)]
pub struct Colors {
    pub canvas: Rgb,
    pub canvas_hover: Rgb,
    pub panel: Rgb,
    pub surface: Rgb,
    pub subtle: Rgb,
    pub selected: Rgb,
    pub bubble_in: Rgb,
    pub bubble_out: Rgb,
    pub reaction_own: Rgb,
    pub border: Rgb,
    pub border_strong: Rgb,
    pub focus: Rgb,
    pub text: Rgb,
    pub text_secondary: Rgb,
    pub text_muted: Rgb,
    pub accent: Rgb,
    pub accent_hover: Rgb,
    pub accent_pressed: Rgb,
    pub accent_disabled: Rgb,
    pub online: Rgb,
    pub link: Rgb,
    pub danger: Rgb,
    pub danger_hover: Rgb,
    pub danger_soft: Rgb,
    pub on_accent: Rgb,
    pub avatar_text: Rgb,
    pub highlight: Rgb,
    pub badge_text: Rgb,
    pub message_sender: Rgb,
    pub reaction_text: Rgb,
    pub day_pill: Rgb,
    pub scrim: Rgb,
    pub message_focus: Rgb,
    pub message_muted: Rgb,
    pub read: Rgb,
    pub input_border: Rgb,
    pub input_hover: Rgb,
    pub chat_title_bar: Rgb,
    pub chat_sidebar: Rgb,
    pub shadow: Rgb,
    pub media_overlay: Rgb,
    pub tile_blue: Rgb,
    pub tile_orange: Rgb,
    pub tile_green: Rgb,
    pub background_jade_start: Rgb,
    pub background_jade_end: Rgb,
    pub background_sky_start: Rgb,
    pub background_sky_end: Rgb,
    pub background_sand_start: Rgb,
    pub background_sand_end: Rgb,
    pub background_night_start: Rgb,
    pub background_night_end: Rgb,
    pub media_overlay_text: Rgb,
    pub tile_glyph: Rgb,
    pub check_mark: Rgb,
    pub title_bar_icon: Rgb,
    pub popup_title_icon: Rgb,
    pub toolbar_icon: Rgb,
    pub navigation_icon: Rgb,
    pub avatar_frame: Rgb,
}

impl Colors {
    const CHANNEL_TINTS: [u32; 7] = [
        0x577fa3, 0x9f7951, 0x52897b, 0x8874a3, 0x788954, 0xa3737c, 0x478997,
    ];
    pub fn channel_backgrounds(&self) -> impl Iterator<Item = Rgb> {
        (0..Self::CHANNEL_TINTS.len()).map(|i| self.channel_background(i))
    }

    pub fn channel_background(&self, position: usize) -> Rgb {
        const ALPHA: u16 = 20;
        let base = self.surface.channels();
        let tint = Rgb(Self::CHANNEL_TINTS[position % Self::CHANNEL_TINTS.len()]).channels();
        let [r, g, b] = std::array::from_fn(|i| {
            let sum = u16::from(base[i]) * (255 - ALPHA) + u16::from(tint[i]) * ALPHA;
            ((sum + 127) / 255) as u8
        });
        Rgb(u32::from_be_bytes([0, r, g, b]))
    }
}

#[derive(Deserialize)]
pub struct Opacity {
    pub scrim: f32,
    pub background_pattern: f32,
    pub popup_shadow: f32,
    pub window_shadow: f32,
    pub media_overlay: f32,
    pub message_hover: f32,
}

#[derive(Deserialize)]
pub struct Window {
    pub resize_border: u16,
    pub radius: u16,
    pub login_width: u16,
    pub login_height: u16,
    pub chat_min_width: u16,
    pub chat_min_height: u16,
    pub chat_width: u16,
    pub chat_height: u16,
}

#[derive(Deserialize)]
pub struct Radius {
    pub small: u8,
    pub medium: u8,
    pub large: u8,
    pub menu: u8,
    pub popup: u8,
    pub dialog: u8,
    pub scroll_handle: u8,
    pub radio: u8,
    pub remove_button: u8,
    pub status_pill: u8,
    pub request_pill: u8,
    pub pill: u8,
    pub round_button: u8,
    pub group_badge: u8,
    pub intro_icon: u8,
    pub row_avatar: u8,
    pub login_avatar: u8,
    pub setting_tile: u8,
    pub avatar_percent: u8,
    pub avatar_frame: u8,
}

#[derive(Deserialize)]
pub struct Font {
    pub families: Vec<String>,
    pub emoji_family: String,
    pub small: u8,
    pub meta: u8,
    pub body: u8,
    pub title: u8,
    pub large: u8,
    pub display: u8,
    pub emoji: u8,
}

#[derive(Deserialize)]
pub struct Weight {
    pub regular: u16,
    pub semibold: u16,
}

#[derive(Deserialize)]
pub struct TitleBar {
    pub show_title: bool,
    pub center_title: bool,
    pub close_left: bool,
    pub controls_left: bool,
    pub height: u16,
    pub button_width: u16,
    pub icon: u16,
    pub margins: [u16; 4],
}

#[derive(Deserialize)]
pub struct Auth {
    pub padding: u16,
    pub spacing: u16,
    pub avatar: u16,
    pub avatar_gap: u16,
    pub server_button: u16,
    pub form_spacing: u16,
    pub control: u16,
}

#[derive(Deserialize)]
pub struct Dialog {
    pub padding: u16,
    pub spacing: u16,
    pub narrow_width: u16,
    pub medium_width: u16,
    pub wide_width: u16,
    pub list_min_height: u16,
    pub list_max_height: u16,
    pub title_margins: [u16; 4],
    pub close_button: u16,
    pub list_margins: [u16; 4],
    pub list_footer_margins: [u16; 4],
    pub list_footer_spacing: u16,
    pub intro_margins: [u16; 4],
    pub intro_spacing: u16,
    pub intro_circle: u16,
    pub intro_icon: u16,
    pub empty_margins: [u16; 4],
    pub empty_spacing: u16,
    pub empty_action_gap: u16,
    pub empty_glyph: u16,
    pub loading_arc: u16,
    pub loading_stroke: u16,
    pub loading_gap: u16,
    pub loading_margin: u16,
    pub toggle_checkbox: bool,
    pub toggle_width: u16,
    pub toggle_height: u16,
    pub checkbox: u16,
}

#[derive(Deserialize)]
pub struct Control {
    pub input: u16,
    pub button: u16,
}

#[derive(Deserialize)]
pub struct Popup {
    pub margin: u16,
    pub shadow_blur: u16,
    pub shadow_offset: u16,
    pub menu_shadow_blur: u16,
    pub menu_shadow_offset: u16,
    pub toast_margins: [u16; 4],
    pub toast_max_width: u16,
}

#[derive(Deserialize)]
pub struct Sidebar {
    pub width: u16,
    pub header_margins: [u16; 4],
    pub header_spacing: u16,
    pub menu_button: u16,
    pub add_button: u16,
    pub search_margins: [u16; 4],
    pub search_scope_margins: [u16; 4],
    pub list_search_margins: [u16; 4],
    pub status_margins: [u16; 4],
    pub contacts_status_margins: [u16; 4],
    pub request_spacing: u16,
    pub request_column_spacing: u16,
}

#[derive(Deserialize)]
pub struct Conversation {
    pub row_height: u16,
    pub avatar: u16,
    pub left: u16,
    pub right: u16,
    pub text_left: u16,
    pub name_top: u16,
    pub preview_top: u16,
    pub unread_height: u16,
    pub unread_padding: u16,
    pub unread_gap: u16,
    pub section_gap: u16,
    pub status_icon: u16,
}

#[derive(Deserialize)]
pub struct List {
    pub user_row_height: u16,
    pub member_row_height: u16,
    pub group_row_height: u16,
    pub group_avatar: u16,
    pub file_row_height: u16,
    pub menu_button: u16,
    pub request_margins: [u16; 4],
    pub request_spacing: u16,
    pub request_text_spacing: u16,
    pub request_avatar: u16,
    pub join_requests_margins: [u16; 4],
    pub join_requests_heading_margins: [u16; 4],
    pub sessions_placeholder_height: u16,
}

#[derive(Deserialize)]
pub struct Drawer {
    pub margins: [u16; 4],
    pub identity_margins: [u16; 4],
    pub identity_spacing: u16,
    pub avatar: u16,
    pub divider_gap: u16,
    pub row_height: u16,
    pub row_margins: [u16; 4],
    pub row_spacing: u16,
}

#[derive(Deserialize)]
pub struct Chat {
    pub header_spacing: u16,
    pub title_button: u16,
    pub title_icon: u16,
    pub search_button: u16,
    pub pinned_margins: [u16; 4],
    pub status_margins: [u16; 4],
    pub selection_button: u16,
    pub pattern_tile: u16,
    pub scroll_overlay_width: u16,
    pub navigator_inset: u16,
}

#[derive(Deserialize)]
pub struct Message {
    pub max_width: u16,
    pub avatar: u16,
    pub avatar_skip: u16,
    pub side_margin: u16,
    pub padding_horizontal: u8,
    pub padding_vertical: u8,
    pub margin_top: u16,
    pub margin_top_attached: u16,
    pub margin_bottom: u16,
    pub radius: u8,
    pub attached_radius: u16,
    pub tail_width: u16,
    pub tail_height: u16,
    pub time_gap: u16,
    pub name_gap: u8,
    pub date_height: u16,
    pub date_margin_top: u16,
    pub date_margin_bottom: u16,
    pub quote_indent: u16,
}

#[derive(Deserialize)]
pub struct Icon {
    pub toolbar: u16,
    pub action: u16,
    pub menu: u16,
}

#[derive(Deserialize)]
pub struct Compose {
    pub button_width: u16,
    pub button_height: u16,
    pub field_min_height: u16,
    pub reply_margins: [u16; 4],
    pub reply_icon: u16,
    pub reply_button: u16,
    pub rows_margins: [u16; 4],
    pub rows_spacing: u16,
    pub field_spacing: u16,
    pub input_spacing: u16,
    pub images_margins: [u16; 4],
    pub images_spacing: u16,
    pub thumbnail: u16,
    pub remove_button: u16,
    pub remove_icon: u16,
    pub attachment_tool_spacing: u16,
    pub attachment_tool_icon: u16,
    pub edit_min_height: u16,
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
pub struct Poll {
    pub handle: u16,
    pub question_margins: [u16; 4],
    pub edit_padding: u16,
    pub option_margins: [u16; 4],
    pub form_margins: [u16; 4],
    pub section_gap: u16,
    pub setting_gap: u16,
    pub feedback_margins: [u16; 4],
    pub actions_margins: [u16; 4],
    pub actions_spacing: u16,
    pub solution_margins: [u16; 4],
    pub solution_line_margins: [u16; 4],
    pub solution_line_spacing: u16,
    pub correct_width: u16,
    pub remove_icon: u16,
    pub add_badge: u16,
    pub results_bar_margins: [u16; 4],
    pub results_bar_spacing: u16,
    pub results_nav_button: u16,
    pub results_nav_icon: u16,
    pub results_column_margins: [u16; 4],
    pub results_heading_margins: [u16; 4],
    pub results_status_margins: [u16; 4],
    pub voter_avatar: u16,
    pub voter_gap: u16,
    pub results_option_margins: [u16; 4],
    pub results_option_line_margins: [u16; 4],
    pub results_rows_margins: [u16; 4],
    pub results_side_min_width: u16,
    pub results_side_max_width: u16,
    pub bar_height: u16,
    pub bar_min_width: u16,
    pub bar_right: u16,
    pub bar_gap: u16,
    pub answer_left: u16,
    pub radio: u16,
}

#[derive(Deserialize)]
pub struct Setting {
    pub row_margins: [u16; 4],
    pub row_spacing: u16,
    pub text_spacing: u16,
    pub tile: u16,
    pub glyph: u16,
    pub page_margins: [u16; 4],
    pub page_spacing: u16,
    pub min_width: u16,
    pub min_height: u16,
    pub header_margins: [u16; 4],
    pub header_spacing: u16,
    pub header_button: u16,
    pub account_min_height: u16,
    pub identity_margins: [u16; 4],
    pub identity_spacing: u16,
    pub account_avatar: u16,
    pub identity_text_spacing: u16,
    pub home_gap: u16,
    pub background_preview_width: u16,
    pub background_preview_height: u16,
}

#[derive(Deserialize)]
pub struct Profile {
    pub avatar: u16,
    pub margins: [u16; 4],
    pub body_margins: [u16; 4],
    pub body_spacing: u16,
    pub header_margins: [u16; 4],
    pub header_spacing: u16,
    pub actions_spacing: u16,
    pub info_margins: [u16; 4],
    pub info_spacing: u16,
    pub label_spacing: u16,
    pub copy_button: u16,
    pub shared_margins: [u16; 4],
    pub decision_margins: [u16; 4],
    pub decision_spacing: u16,
    pub decision_button_min_width: u16,
    pub action_icon: u16,
    pub action_height: u16,
    pub action_inset: u16,
    pub action_text_column: u16,
    pub add_contact_margins: [u16; 4],
    pub bundle_margins: [u16; 4],
    pub bundle_spacing: u16,
    pub bundle_stream_margins: [u16; 4],
}

#[derive(Deserialize)]
pub struct Group {
    pub min_width: u16,
    pub min_height: u16,
    pub margins: [u16; 4],
    pub header_button: u16,
    pub title_height: u16,
    pub identity_margins: [u16; 4],
    pub identity_spacing: u16,
    pub quick_spacing: u16,
    pub overview_margins: [u16; 4],
    pub overview_spacing: u16,
    pub details_margins: [u16; 4],
    pub details_spacing: u16,
    pub announcement_max_height: u16,
    pub announcement_edit_height: u16,
    pub create_identity_spacing: u16,
    pub create_top_gap: u16,
    pub create_list_min_height: u16,
    pub create_badge: u16,
}

#[derive(Deserialize)]
pub struct Metrics {
    pub window: Window,
    pub radius: Radius,
    pub font: Font,
    pub weight: Weight,
    pub title_bar: TitleBar,
    pub auth: Auth,
    pub dialog: Dialog,
    pub control: Control,
    pub popup: Popup,
    pub sidebar: Sidebar,
    pub conversation: Conversation,
    pub list: List,
    pub drawer: Drawer,
    pub chat: Chat,
    pub message: Message,
    pub icon: Icon,
    pub compose: Compose,
    pub emoji: Emoji,
    pub poll: Poll,
    pub setting: Setting,
    pub profile: Profile,
    pub group: Group,
}

impl Sidebar {
    pub fn header_height(&self) -> u16 {
        self.menu_button + self.header_margins[1] + self.header_margins[3]
    }
}

pub struct Theme {
    pub opacity: Opacity,
    pub colors: Colors,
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

fn parse(source: &str) -> serde_json::Result<Theme> {
    let mut json: Value = serde_json::from_str(source)?;
    let mut metrics = serde_json::from_str(include_str!("../../../qt/themes/metrics.json"))?;
    if let Some(overrides) = json.get_mut("metrics") {
        merge(&mut metrics, overrides.take());
    }
    let metrics: Metrics = serde_json::from_value(metrics)?;
    let colors: Colors = serde_json::from_value(json["colors"].take())?;
    let theme = Theme {
        opacity: serde_json::from_value(json["opacity"].take())?,
        colors,
        metrics,
        avatars: serde_json::from_value(json["avatars"].take())?,
    };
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
                    parse(include_str!(concat!("../../../qt/themes/", $name, ".json")))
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
    }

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
