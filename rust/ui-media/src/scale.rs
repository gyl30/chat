use crate::preferences;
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
        Self::from_percent(preferences::load(FILE).unwrap_or_default())
    }

    pub fn save(self) -> io::Result<()> {
        preferences::save(FILE, self.0)
    }

    pub fn factor() -> f32 {
        static STARTUP: OnceLock<UiScale> = OnceLock::new();
        STARTUP.get_or_init(Self::load).0.max(100) as f32 / 100.
    }

    // Qt、Slint 和 GPUI X11 在初始化时从环境读取 DPI。保留启动器显式指定的值。
    pub fn configure_backend(variable: &str) {
        let choice = Self::load();
        if choice == Self::default() || std::env::var_os(variable).is_some() {
            return;
        }
        let factor = (f32::from(choice.0) / 100.).to_string();
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // 替换当前进程，避免在可能已有线程的进程内修改环境。
            let error = match std::env::current_exe() {
                Ok(exe) => std::process::Command::new(exe)
                    .args(std::env::args_os().skip(1))
                    .env(variable, factor)
                    .exec(),
                Err(error) => error,
            };
            eprintln!("无法应用界面缩放：{error}");
        }
        #[cfg(windows)]
        // SAFETY: Windows 允许并发设置环境变量。
        unsafe {
            std::env::set_var(variable, factor)
        }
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
