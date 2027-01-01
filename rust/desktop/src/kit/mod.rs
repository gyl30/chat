//! 与 Qt 客户端外观一致的公共控件。颜色和尺寸都来自共用的主题文件。
mod area;
mod dialog;
mod feedback;
mod fields;
mod gradient;
pub(crate) mod input;
mod label;
mod look;
mod menu;
mod motion;
mod panel;
mod press;
mod rim;
mod rows;
mod scrim;
mod scroll;
mod shade;
mod skin;
mod tabs;
mod text;
mod tip;

pub(crate) use dialog::{Confirm, Prompt, unfocus};
pub(crate) use feedback::{Toast, ToastEvent};
pub(crate) use input::{capture_keys, key_area, track, watch_field};
pub(crate) use look::{Cap, Face, Look};
pub(crate) use menu::{Entry, Key, Popup, PopupEvent};
pub(crate) use motion::{Effect, FAST, Fade, SLOW, STANDARD, animate};
pub(crate) use panel::{Floating, PanelEvent};
pub(crate) use press::{Press, Spot, Status, press};
pub(crate) use rim::Input;
pub(crate) use rows::{Line, Person, presence_dot};
pub(crate) use scroll::Place;
pub(crate) use text::{LINE, Size};
pub(crate) use tip::{DELAY as TIP_DELAY, InlineTip};

use crate::appearance::rgb;
use iced::{
    Color, Element,
    widget::{Svg, svg},
};

pub type Ui<'a> = Element<'a, crate::Action>;

/// 内置图标，名称对应 qt/resources/icons 下的文件。
macro_rules! icon {
    ($name:literal) => {
        &include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../qt/resources/icons/",
            $name,
            ".svg"
        ))[..]
    };
}
pub(crate) use icon;

pub type Glyph = &'static [u8];

/// 当前主题下的控件工厂，由 `App::kit` 取得。
#[derive(Clone, Copy)]
pub struct Kit {
    pub skin: &'static chat_theme::Theme,
    pub mode: chat_theme::Preference,
    /// 用户或系统要求减少动态效果。
    pub still: bool,
    /// 正在画被其他弹窗压住的弹窗，标题栏显示为非活动状态。
    faded: bool,
}

impl Kit {
    pub(crate) fn colors(self) -> &'static chat_theme::Colors {
        &self.skin.colors
    }

    pub(crate) fn metrics(self) -> &'static chat_theme::Metrics {
        &self.skin.metrics
    }

    pub(crate) fn glyph<'a>(self, icon: Glyph, side: u16, color: Color) -> Svg<'a, iced::Theme> {
        svg(svg::Handle::from_memory(icon))
            .width(f32::from(side))
            .height(f32::from(side))
            .style(move |_, _| svg::Style { color: Some(color) })
    }

    /// 弹窗标题栏和侧栏用的次要图标颜色。
    pub(crate) fn quiet_glyph<'a>(self, icon: Glyph, side: u16) -> Svg<'a, iced::Theme> {
        self.glyph(icon, side, rgb(self.colors().navigation_icon))
    }
}

impl crate::App {
    pub(crate) fn kit(&self) -> Kit {
        Kit {
            skin: self.skin(),
            mode: self.mode(),
            still: self.still(),
            faded: self.behind.get(),
        }
    }
}
