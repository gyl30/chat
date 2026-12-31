//! 各项设置的初始值，没有保存过的沿用 Qt 客户端的设置。
use crate::appearance::Preference;
use chat_theme::Background;
use chat_ui_media::preferences::qt;
pub use chat_ui_media::preferences::{load, save};

pub fn appearance() -> Preference {
    let imported = || {
        Some(match qt::text("appearance/mode")?.as_str() {
            "light" => Preference::Light,
            "dark" => Preference::Dark,
            "xp" => Preference::Xp,
            "platinum" => Preference::Platinum,
            "aqua" => Preference::Aqua,
            _ => Preference::System,
        })
    };
    Preference::load().or_else(imported).unwrap_or_default()
}

pub fn background() -> Background {
    let imported = || {
        let index: usize = qt::text("appearance/chat_background")?.parse().ok()?;
        Background::ALL.get(index).copied()
    };
    load("background.json").unwrap_or_else(|_| imported().unwrap_or_default())
}

pub fn control_enter() -> bool {
    load("control_enter.json")
        .unwrap_or_else(|_| qt::text("chat/send_key").as_deref() == Some("ctrl_enter"))
}

pub fn reduce_motion() -> bool {
    load("reduce_motion.json")
        .unwrap_or_else(|_| qt::flag("appearance/reduce_motion").unwrap_or_default())
}
