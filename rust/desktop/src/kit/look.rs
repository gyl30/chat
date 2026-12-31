use super::{Kit, Status};
use crate::appearance::rgb;
use iced::{Background, Border, Color, border};

/// 控件某一刻的外观。
#[derive(Clone, Copy, Debug, Default)]
pub struct Face {
    pub background: Option<Background>,
    pub text: Option<Color>,
    pub border: Border,
}

/// 按钮种类，每一种对应 Qt 样式表里的一组规则。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// 弹窗里的普通按钮。
    Plain,
    /// 普通按钮，文字为危险色。
    PlainDanger,
    /// 强调按钮，`primary="true"`。
    Primary,
    /// 确认删除等危险操作。
    Danger,
    /// 列表弹窗底部的文字按钮，`dialogFooterButton`。
    Footer,
    /// 无边框的链接色按钮。
    Link,
    /// 无边框，悬停时出现浅红底色，用于退出登录。
    Logout,
    /// 侧栏顶部的图标按钮，`navigationTool`。
    Navigation,
    /// 弹窗标题栏的关闭和返回按钮。
    Close,
    /// 输入栏和聊天标题栏的图标按钮，背景为圆形。
    Compose,
    /// 直角整行按钮，用于抽屉和资料条目。
    Row,
    /// 整行按钮的选中状态。
    RowSelected,
    /// 圆角列表项。
    Item,
    ItemSelected,
    /// 资料页的一排操作，`profileAction`。
    Action,
    ActionDanger,
}

impl Look {
    pub(super) fn semibold(self) -> bool {
        matches!(self, Self::Primary | Self::Footer)
    }

    pub(super) fn border(self) -> f32 {
        if self == Self::Danger { 2. } else { 1. }
    }

    pub(super) fn side_padding(self) -> f32 {
        if self == Self::Footer { 14. } else { 12. }
    }
}

impl Kit {
    /// 列表行：当前行只用选中底色表示，不画焦点框。
    pub(crate) fn list_row(self, selected: bool) -> impl Fn(Status, bool) -> Face {
        move |status, focused| {
            let look = if selected || focused {
                Look::RowSelected
            } else {
                Look::Row
            };
            self.face(look, status, false)
        }
    }

    pub(crate) fn face(self, look: Look, status: Status, focused: bool) -> Face {
        let c = self.colors();
        let radius = &self.metrics().radius;
        let color = |value| Some(rgb(value));
        let outline = |width: f32, value: Color, radius: u8| {
            border::rounded(radius).width(width).color(value)
        };
        let clear = Color::TRANSPARENT;
        // 悬停、按下时的底色；第三项是平时的底色。
        let tint = |hovered, pressed, idle: Option<chat_theme::Rgb>| {
            match status {
                Status::Hovered => Some(hovered),
                Status::Pressed => Some(pressed),
                _ => idle,
            }
            .map(|value| rgb(value).into())
        };
        let ring = |idle: Color| if focused { rgb(c.focus) } else { idle };
        let disabled = status == Status::Disabled;
        let ink = |value| color(if disabled { c.text_muted } else { value });
        match look {
            Look::Plain | Look::PlainDanger => Face {
                background: tint(c.canvas_hover, c.selected, Some(c.surface)),
                text: ink(if look == Look::Plain {
                    c.text
                } else {
                    c.danger
                }),
                border: outline(
                    1.,
                    ring(rgb(if disabled { c.border } else { c.input_border })),
                    radius.medium,
                ),
            },
            Look::Primary => Face {
                background: Some(
                    rgb(match status {
                        Status::Idle => c.accent,
                        Status::Hovered => c.accent_hover,
                        Status::Pressed => c.accent_pressed,
                        Status::Disabled => c.accent_disabled,
                    })
                    .into(),
                ),
                text: ink(c.on_accent),
                border: outline(
                    1.,
                    if focused { rgb(c.on_accent) } else { clear },
                    radius.medium,
                ),
            },
            Look::Danger => Face {
                background: tint(c.danger_hover, c.danger_hover, Some(c.danger)),
                text: color(c.on_accent),
                border: outline(
                    2.,
                    if focused { rgb(c.danger_soft) } else { clear },
                    radius.medium,
                ),
            },
            Look::Footer => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.accent),
                border: outline(1., ring(clear), radius.medium),
            },
            Look::Link => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.link),
                border: outline(1., ring(clear), radius.medium),
            },
            Look::Logout => Face {
                background: tint(c.danger_soft, c.danger_soft, None),
                text: ink(c.danger),
                border: outline(
                    1.,
                    if focused { rgb(c.danger) } else { clear },
                    radius.medium,
                ),
            },
            Look::Navigation => Face {
                background: tint(c.subtle, c.selected, None),
                text: ink(c.text_secondary),
                border: outline(1., ring(clear), radius.medium),
            },
            Look::Close => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.text),
                border: outline(1., ring(clear), radius.medium),
            },
            Look::Compose => Face {
                background: tint(c.canvas_hover, c.selected, None),
                text: ink(c.text),
                border: outline(1., ring(clear), radius.round_button),
            },
            Look::Row | Look::RowSelected | Look::Item | Look::ItemSelected => {
                let selected = matches!(look, Look::RowSelected | Look::ItemSelected);
                let square = matches!(look, Look::Row | Look::RowSelected);
                Face {
                    background: if selected {
                        Some(rgb(c.selected).into())
                    } else {
                        tint(c.canvas_hover, c.selected, None)
                    },
                    text: ink(c.text),
                    border: outline(1., ring(clear), if square { 0 } else { radius.medium }),
                }
            }
            Look::Action | Look::ActionDanger => Face {
                background: tint(c.canvas_hover, c.selected, Some(c.subtle)),
                text: ink(if look == Look::Action {
                    c.text
                } else {
                    c.danger
                }),
                border: outline(1., ring(rgb(c.border)), radius.medium),
            },
        }
    }
}
