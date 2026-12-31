use crate::preferences::{self, qt};
use std::{fmt, io, sync::OnceLock};

const FILE: &str = "ui-scale.json";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct UiScale(u16);

impl UiScale {
    pub const ALL: [Self; 6] = [
        Self(0),
        Self(100),
        Self(125),
        Self(150),
        Self(175),
        Self(200),
    ];

    fn from_percent(percent: u16) -> Self {
        Self::ALL
            .into_iter()
            .find(|choice| choice.0 == percent)
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        let imported = || qt::text("appearance/ui_scale_percent")?.parse().ok();
        Self::from_percent(
            preferences::load(FILE).unwrap_or_else(|_| imported().unwrap_or_default()),
        )
    }

    pub fn save(self) -> io::Result<()> {
        preferences::save(FILE, self.0)
    }

    fn startup() -> Self {
        static STARTUP: OnceLock<UiScale> = OnceLock::new();
        *STARTUP.get_or_init(Self::load)
    }

    pub fn factor() -> f32 {
        Self::startup().0.max(100) as f32 / 100.
    }

    /// 自动缩放时与 Qt 相同，X11 上按屏幕的物理尺寸计算。
    pub fn window_system_choice() -> Option<(&'static str, &'static str)> {
        const NAME: &str = "WINIT_X11_SCALE_FACTOR";
        let automatic = Self::startup().0 == 0 && std::env::var_os(NAME).is_none();
        automatic.then_some((NAME, "randr"))
    }
}

impl fmt::Display for UiScale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            0 => f.write_str("自动"),
            percent => write!(f, "{percent}%"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_choices_match_qt_and_reject_unknown_values() {
        assert_eq!(
            UiScale::ALL.map(|v| v.to_string()),
            ["自动", "100%", "125%", "150%", "175%", "200%"]
        );
        for choice in UiScale::ALL {
            assert_eq!(UiScale::from_percent(choice.0), choice);
        }
        for bad in [1, 99, 130, 201, u16::MAX] {
            assert_eq!(UiScale::from_percent(bad), UiScale::default());
        }
    }
}
