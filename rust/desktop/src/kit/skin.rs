//! 三套经典主题的控件外观表，数值与 qt/themes 下的 xp.qss、platinum.qss、aqua.qss 一一对应。
//! 控件按用途向这里取外观，自身不区分主题；浅色和深色主题没有外观表，颜色直接来自配色。
use super::look::Face;
use chat_theme::Preference;
use iced::{
    Background, Border, Color, Degrees, Padding,
    border::{self, Radius},
    gradient::Linear,
};

pub(super) const fn color(value: u32) -> Color {
    Color::from_rgb8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

type Stops = &'static [(f32, u32)];

#[derive(Clone, Copy, Debug)]
pub(super) enum Fill {
    Flat(u32),
    Down(Stops),
    Across(Stops),
    /// 从左上到右下。
    Diagonal(Stops),
    /// 两种颜色逐行交替。
    Stripes(u32, u32),
    Glow(&'static Glow),
}

/// 径向渐变，位置和半径是相对边长的比例。
#[derive(Clone, Copy, Debug)]
pub struct Glow {
    pub center: f32,
    pub radius: f32,
    pub focus: (f32, f32),
    pub stops: Stops,
}

impl Fill {
    pub(super) fn background(self) -> Option<Background> {
        let (angle, stops) = match self {
            Self::Flat(value) => return Some(color(value).into()),
            Self::Down(stops) => (180., stops),
            Self::Across(stops) => (90., stops),
            Self::Diagonal(stops) => (135., stops),
            Self::Stripes(..) | Self::Glow(_) => return None,
        };
        let gradient = stops
            .iter()
            .fold(Linear::new(Degrees(angle)), |line, &(at, value)| {
                line.add_stop(at, color(value))
            });
        Some(gradient.into())
    }
}

/// 上、右、下、左四边的颜色。
type Sides = [u32; 4];

const fn even(value: u32) -> Sides {
    [value; 4]
}

/// 控件在一种状态下的底色、边框和文字颜色。
#[derive(Clone, Copy, Debug)]
pub(super) struct Plate {
    fill: Fill,
    sides: Sides,
    width: u8,
    ink: Option<u32>,
}

const fn plate(fill: Fill, sides: Sides) -> Plate {
    Plate {
        fill,
        sides,
        width: 1,
        ink: None,
    }
}

impl Plate {
    const fn thick(self) -> Self {
        Self { width: 2, ..self }
    }

    const fn ink(self, value: u32) -> Self {
        Self {
            ink: Some(value),
            ..self
        }
    }

    pub(super) fn face(self, radius: impl Into<Radius>) -> Face {
        let face = Face {
            background: self.fill.background(),
            text: self.ink.map(color),
            border: Border {
                color: color(self.sides[0]),
                width: self.width.into(),
                radius: radius.into(),
            },
            ..Face::default()
        }
        .edged(if self.width == 0 {
            [Color::TRANSPARENT; 4]
        } else {
            self.sides.map(color)
        });
        match self.fill {
            Fill::Stripes(first, second) => face.striped(color(first), color(second)),
            Fill::Glow(glow) => face.glowing(*glow),
            _ => face,
        }
    }
}

/// 同一个按钮的四种状态。
#[derive(Clone, Copy, Debug)]
pub(super) struct Button {
    pub idle: Plate,
    pub hovered: Plate,
    pub pressed: Plate,
    pub disabled: Plate,
}

/// 标题栏：底色、顶部和底部的线、文字颜色，以及标题后面的底色。
#[derive(Clone, Copy, Debug)]
pub(super) struct Bar {
    fill: Fill,
    top: Option<u32>,
    bottom: u32,
    pub ink: u32,
    pub label: Option<u32>,
}

/// 聊天标题栏、输入栏等横条。
#[derive(Clone, Copy, Debug)]
pub(super) struct Strip {
    pub fill: Fill,
    pub line: u32,
}

impl Bar {
    pub(super) fn face(self, corner: f32) -> Face {
        let clear = Color::TRANSPARENT;
        let sides = [
            self.top.map_or(clear, color),
            clear,
            color(self.bottom),
            clear,
        ];
        Plate {
            width: 0,
            ..plate(self.fill, even(0))
        }
        .face(border::top(corner))
        .edged(sides)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Caps {
    pub close: Button,
    pub minimize: Button,
    pub maximize: Button,
    pub other: Button,
    /// 被其他弹窗压住时的按钮。
    pub faded: Plate,
    pub radius: f32,
    /// 按钮图形与点按范围之间的水平和垂直留白。
    pub margin: (f32, f32),
    pub dialog_margin: f32,
    /// 键盘焦点的边框，没有时用主题的焦点色。
    pub focus: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Combo {
    pub plate: Plate,
    pub radius: f32,
    pub padding: f32,
    pub drop_width: f32,
    pub drop: Button,
    /// 箭头按钮左侧的分隔线。没有边框的按钮用透明色。
    pub drop_line: Option<u32>,
    pub list_edge: u32,
    /// 展开的列表用强调色标出当前行，文字右移并显示对勾。
    pub list_filled: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    pub idle: Plate,
    pub hovered: Plate,
    pub checked: Plate,
    pub chosen: Plate,
    pub side: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Menu {
    pub edge: u32,
    pub outer: f32,
    pub inset: f32,
    pub row: f32,
    pub separator: (f32, u32),
    pub selected: Fill,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Rail {
    pub track: Plate,
    pub thumb: Plate,
    pub hovered_edge: u32,
    pub radius: f32,
    pub margin: f32,
}

impl Rail {
    /// 底色加左侧一条线。
    pub(super) fn track_face(&self) -> Face {
        let clear = Color::TRANSPARENT;
        Plate {
            width: 0,
            ..self.track
        }
        .face(0.)
        .edged([clear, clear, clear, color(self.track.sides[0])])
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Drawer {
    pub account: Fill,
    pub account_hovered: Fill,
    pub line: (u8, u32),
    pub name: u32,
    pub username: u32,
    pub fill: u32,
    pub edge: u32,
    pub divider: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Tabs {
    pub idle: Plate,
    pub hovered: Plate,
    pub chosen: Plate,
    pub padding: Padding,
    pub gap: f32,
    pub radius: f32,
    /// 连成一排、只在两端有圆角；否则每个标签上方两角是圆的，下边没有线。
    pub joined: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Skin {
    pub button: Button,
    pub primary: Button,
    pub danger: Button,
    pub button_radius: f32,
    pub button_padding: f32,
    pub primary_bold: bool,
    pub footer_width: f32,
    pub footer_padding: f32,
    /// 跳转按钮的高度和左右留白。
    pub jump: (f32, f32),
    /// 弹窗里整行按钮悬停时的边框。
    pub entry_hover: Option<u32>,
    pub field: Sides,
    pub search: Sides,
    pub search_hover: Option<Sides>,
    pub search_focus: Option<u32>,
    pub search_radius: f32,
    pub search_padding: f32,
    pub compose: Sides,
    pub selection: Color,
    pub combo: Combo,
    pub mark: Mark,
    pub menu: Menu,
    pub tooltip: Plate,
    pub toast: Plate,
    pub toast_error: u32,
    pub caps: Caps,
    pub dialog_edge: u32,
    pub bar: Bar,
    pub bar_faded: Bar,
    pub bar_bold: bool,
    pub header: Strip,
    pub footer: Strip,
    pub drawer: Drawer,
    pub rail: Rail,
    pub heading: u32,
    /// 弹窗内分隔线的上下两行颜色。
    pub groove: u32,
    pub tabs: Tabs,
}

pub(super) fn skin(mode: Preference) -> Option<&'static Skin> {
    match mode {
        Preference::Xp => Some(&XP),
        Preference::Platinum => Some(&PLATINUM),
        Preference::Aqua => Some(&AQUA),
        _ => None,
    }
}

const XP_HOT: u32 = 0xe59700;
const XP_UP: Fill = Fill::Down(&[(0., 0xffffff), (0.86, 0xecebe6), (1., 0xd6d0c5)]);
const XP_LIT: Fill = Fill::Down(&[(0., 0xffffff), (0.86, 0xf3f2ee), (1., 0xe0dbd1)]);
const XP_DOWN: Fill = Fill::Down(&[(0., 0xd6d0c5), (0.14, 0xe5e3db), (1., 0xf2f1ec)]);
const XP_OFF: Plate = plate(Fill::Flat(0xf5f4ea), even(0xc9c7ba)).ink(0xaca899);
const XP_RED: Fill = Fill::Down(&[(0., 0xe8805f), (1., 0xb8360f)]);
const XP_BLUE: Fill = Fill::Down(&[
    (0., 0x3c8cf6),
    (0.08, 0x2d74ea),
    (0.18, 0x1462dd),
    (0.55, 0x0a5ad8),
    (0.88, 0x0853cf),
    (1., 0x0640ae),
]);

const fn xp_cap(idle: Stops, hovered: Stops, pressed: Stops) -> Button {
    let idle = plate(Fill::Diagonal(idle), even(0xffffff));
    Button {
        idle,
        hovered: plate(Fill::Diagonal(hovered), even(0xffffff)),
        pressed: plate(Fill::Diagonal(pressed), even(0xffffff)),
        disabled: idle,
    }
}

const XP_CAP: Button = xp_cap(
    &[(0., 0x7daaf8), (0.45, 0x3a72e6), (1., 0x1c4fc9)],
    &[(0., 0xa4c5fb), (0.45, 0x5a8df0), (1., 0x2c5fd8)],
    &[(0., 0x1c4fc9), (1., 0x3a72e6)],
);
const XP_DROP: Plate = plate(
    Fill::Diagonal(&[(0., 0xdce6fd), (1., 0xb0c6f6)]),
    even(0xb2c6f3),
);
const XP_MARK: Plate = plate(
    Fill::Diagonal(&[(0., 0xdcdcd7), (1., 0xffffff)]),
    even(0x1c5180),
);

const XP_TAB: u32 = 0x919b9c;
const XP_TAB_HOT: u32 = 0xffc83c;

/// 顶部有两像素的橙色线。
const fn xp_tab(stops: Stops, bottom: u32) -> Plate {
    plate(Fill::Down(stops), [XP_TAB_HOT, XP_TAB, bottom, XP_TAB])
}

static XP: Skin = Skin {
    tabs: Tabs {
        idle: plate(
            Fill::Down(&[(0., 0xffffff), (1., 0xecebe5)]),
            [XP_TAB, XP_TAB, 0xecebe5, XP_TAB],
        ),
        hovered: xp_tab(
            &[
                (0., XP_TAB_HOT),
                (0.08, XP_TAB_HOT),
                (0.081, 0xffffff),
                (1., 0xffffff),
            ],
            0xffffff,
        ),
        chosen: xp_tab(
            &[
                (0., XP_TAB_HOT),
                (0.08, XP_TAB_HOT),
                (0.081, 0xfcfcfe),
                (1., 0xfcfcfe),
            ],
            0xfcfcfe,
        ),
        padding: Padding {
            top: 6.,
            right: 11.,
            bottom: 4.,
            left: 11.,
        },
        gap: 1.,
        radius: 3.,
        joined: false,
    },
    button: Button {
        idle: plate(XP_UP, even(0x003c74)).ink(0),
        hovered: plate(XP_LIT, even(XP_HOT)).ink(0),
        pressed: plate(XP_DOWN, even(XP_HOT)).ink(0),
        disabled: XP_OFF,
    },
    primary: Button {
        idle: plate(XP_UP, even(0x4a7fd8)).ink(0).thick(),
        hovered: plate(XP_LIT, even(XP_HOT)).ink(0).thick(),
        pressed: plate(XP_DOWN, even(XP_HOT)).ink(0).thick(),
        disabled: XP_OFF.thick(),
    },
    danger: Button {
        idle: plate(XP_RED, even(0x7a1607)).ink(0xffffff),
        hovered: plate(XP_RED, even(XP_HOT)).ink(0xffffff),
        pressed: plate(XP_RED, even(XP_HOT)).ink(0xffffff),
        disabled: XP_OFF,
    },
    button_radius: 3.,
    button_padding: 12.,
    primary_bold: false,
    footer_width: 75.,
    footer_padding: 10.,
    jump: (36., 9.),
    entry_hover: Some(XP_HOT),
    field: even(0x7f9db9),
    search: even(0x7f9db9),
    search_hover: None,
    search_focus: Some(0x7f9db9),
    search_radius: 0.,
    search_padding: 6.,
    compose: even(0x7f9db9),
    selection: Color::from_rgba8(0x31, 0x6a, 0xc5, 0.4),
    combo: Combo {
        plate: plate(Fill::Flat(0xffffff), even(0x7f9db9)),
        radius: 0.,
        padding: 11.,
        drop_width: 19.,
        drop: Button {
            idle: XP_DROP,
            hovered: plate(
                Fill::Diagonal(&[(0., 0xeef3fe), (1., 0xc6d7fa)]),
                even(0xb2c6f3),
            ),
            pressed: XP_DROP,
            disabled: XP_DROP,
        },
        drop_line: None,
        list_edge: 0,
        list_filled: false,
    },
    mark: Mark {
        idle: XP_MARK,
        hovered: Plate {
            sides: even(XP_HOT),
            ..XP_MARK
        },
        checked: plate(Fill::Flat(0xffffff), even(0x1c5180)),
        chosen: plate(
            Fill::Glow(&Glow {
                center: 0.5,
                radius: 0.5,
                focus: (0.4, 0.4),
                stops: &[
                    (0., 0x5dd35d),
                    (0.38, 0x21a121),
                    (0.42, 0xffffff),
                    (1., 0xffffff),
                ],
            }),
            even(0x1c5180),
        ),
        side: 15.,
        radius: 0.,
    },
    menu: Menu {
        edge: 0xaca899,
        outer: 3.,
        inset: 3.,
        row: 8.,
        separator: (7., 0xaca899),
        selected: Fill::Flat(0x316ac5),
    },
    tooltip: plate(Fill::Flat(0xffffe1), even(0)).ink(0),
    toast: plate(Fill::Flat(0xffffe1), even(0)).ink(0),
    toast_error: 0x9e1f0b,
    caps: Caps {
        close: xp_cap(
            &[(0., 0xee9c80), (0.45, 0xd9572f), (1., 0xb53a13)],
            &[(0., 0xf6bba6), (0.45, 0xe86f48), (1., 0xc8461d)],
            &[(0., 0xb53a13), (1., 0xd9572f)],
        ),
        minimize: XP_CAP,
        maximize: XP_CAP,
        other: XP_CAP,
        faded: plate(
            Fill::Diagonal(&[(0., 0xb4c6f2), (1., 0x8da5e3)]),
            even(0xd8e4f8),
        ),
        radius: 3.,
        margin: (1., 3.),
        dialog_margin: 0.,
        focus: Some(0xffc83c),
    },
    dialog_edge: 0x0831a8,
    bar: Bar {
        fill: XP_BLUE,
        top: None,
        bottom: 0x0831a8,
        ink: 0xffffff,
        label: None,
    },
    bar_faded: Bar {
        fill: Fill::Down(&[(0., 0xa6b9ef), (0.2, 0x8fa6e6), (1., 0x7a96df)]),
        top: None,
        bottom: 0x6f86c9,
        ink: 0xd8e4f8,
        label: None,
    },
    bar_bold: true,
    header: Strip {
        fill: Fill::Down(&[(0., 0xffffff), (1., 0xece9d8)]),
        line: 0xaca899,
    },
    footer: Strip {
        fill: Fill::Flat(0xece9d8),
        line: 0xffffff,
    },
    drawer: Drawer {
        account: Fill::Down(&[(0., 0x3c8cf6), (0.12, 0x1462dd), (1., 0x0a4fc4)]),
        account_hovered: Fill::Down(&[(0., 0x5aa0f8), (0.12, 0x2a74e6), (1., 0x155bd0)]),
        line: (2, XP_HOT),
        name: 0xffffff,
        username: 0xffffff,
        fill: 0xffffff,
        edge: 0x0831a8,
        divider: None,
    },
    rail: Rail {
        track: plate(Fill::Flat(0xf7f7f2), even(0xeeede5)),
        thumb: plate(
            Fill::Across(&[(0., 0xd2defc), (0.5, 0xc1d3fb), (1., 0xadc3f4)]),
            even(0x9ab0e8),
        ),
        hovered_edge: 0x7e9de3,
        radius: 2.,
        margin: 1.,
    },
    heading: 0x0a246a,
    groove: 0xaca899,
};

const MAC_UP: Fill = Fill::Down(&[(0., 0xffffff), (1., 0xd4d4d4)]);
const MAC_LIT: Fill = Fill::Down(&[(0., 0xffffff), (1., 0xe4e4f2)]);
const MAC_DOWN: Plate = plate(Fill::Flat(0x555555), even(0)).ink(0xffffff);
const MAC_OFF: Plate = plate(Fill::Flat(0xeeeeee), even(0x999999)).ink(0x999999);
const MAC_RED: Fill = Fill::Down(&[(0., 0xe66b6b), (1., 0xbb3333)]);
const MAC_SUNK: Sides = [0x555555, 0xbbbbbb, 0xbbbbbb, 0x555555];
const MAC_CAP: Button = Button {
    idle: plate(
        Fill::Diagonal(&[(0., 0xffffff), (1., 0x9a9a9a)]),
        even(0x333333),
    ),
    hovered: plate(
        Fill::Diagonal(&[(0., 0xffffff), (1., 0xbdbdbd)]),
        even(0x333333),
    ),
    pressed: plate(
        Fill::Diagonal(&[(0., 0x666666), (1., 0xbbbbbb)]),
        even(0x333333),
    ),
    disabled: plate(Fill::Flat(0xdddddd), even(0x999999)),
};
/// 两个平台主题的下拉箭头没有自己的边框。
const BARE: Sides = even(0);
const MAC_DROP: Plate = Plate {
    width: 0,
    ..plate(Fill::Down(&[(0., 0xffffff), (1., 0xd4d4d4)]), BARE)
};
const MAC_MARK: Plate = plate(Fill::Diagonal(&[(0., 0xcccccc), (1., 0xffffff)]), even(0));

static PLATINUM: Skin = Skin {
    tabs: Tabs {
        idle: plate(
            Fill::Down(&[(0., 0xeeeeee), (1., 0xbbbbbb)]),
            [0, 0, 0xbbbbbb, 0],
        ),
        hovered: plate(
            Fill::Down(&[(0., 0xf6f6f6), (1., 0xc8c8c8)]),
            [0, 0, 0xc8c8c8, 0],
        ),
        chosen: plate(Fill::Flat(0xeeeeee), [0, 0, 0xeeeeee, 0]).ink(0x6666cc),
        padding: Padding {
            top: 4.,
            right: 13.,
            bottom: 3.,
            left: 13.,
        },
        gap: 2.,
        radius: 4.,
        joined: false,
    },
    button: Button {
        idle: plate(MAC_UP, even(0)).ink(0),
        hovered: plate(MAC_LIT, even(0)).ink(0),
        pressed: MAC_DOWN,
        disabled: MAC_OFF,
    },
    primary: Button {
        idle: plate(MAC_UP, even(0)).ink(0).thick(),
        hovered: plate(MAC_LIT, even(0)).ink(0).thick(),
        pressed: MAC_DOWN.thick(),
        disabled: MAC_OFF.thick(),
    },
    danger: Button {
        idle: plate(Fill::Down(&[(0., 0xdd5555), (1., 0xaa2222)]), even(0))
            .ink(0xffffff)
            .thick(),
        hovered: plate(MAC_RED, even(0)).ink(0xffffff).thick(),
        pressed: plate(MAC_RED, even(0)).ink(0xffffff).thick(),
        disabled: MAC_OFF.thick(),
    },
    button_radius: 4.,
    button_padding: 12.,
    primary_bold: true,
    footer_width: 69.,
    footer_padding: 12.,
    jump: (24., 13.),
    entry_hover: None,
    field: MAC_SUNK,
    search: MAC_SUNK,
    search_hover: Some(MAC_SUNK),
    search_focus: None,
    search_radius: 0.,
    search_padding: 6.,
    compose: MAC_SUNK,
    selection: color(0xccccff),
    combo: Combo {
        plate: plate(MAC_UP, even(0)),
        radius: 4.,
        padding: 11.,
        drop_width: 19.,
        drop: Button {
            idle: MAC_DROP,
            hovered: Plate {
                fill: Fill::Down(&[(0., 0xf0f0f0), (1., 0xc7c7c7)]),
                ..MAC_DROP
            },
            pressed: MAC_DROP,
            disabled: MAC_DROP,
        },
        drop_line: Some(0),
        list_edge: 0,
        list_filled: true,
    },
    mark: Mark {
        idle: MAC_MARK,
        hovered: MAC_MARK,
        checked: plate(Fill::Flat(0xffffff), even(0)),
        chosen: plate(
            Fill::Glow(&Glow {
                center: 0.5,
                radius: 0.5,
                focus: (0.5, 0.5),
                stops: &[(0., 0), (0.42, 0), (0.48, 0xffffff), (1., 0xffffff)],
            }),
            even(0),
        ),
        side: 14.,
        radius: 0.,
    },
    menu: Menu {
        edge: 0,
        outer: 3.,
        inset: 1.,
        row: 8.,
        separator: (7., 0x999999),
        selected: Fill::Flat(0x6666cc),
    },
    tooltip: plate(Fill::Flat(0xffffcc), even(0)).ink(0),
    toast: plate(Fill::Flat(0xffffcc), even(0)).ink(0),
    toast_error: 0,
    caps: Caps {
        close: MAC_CAP,
        minimize: MAC_CAP,
        maximize: MAC_CAP,
        other: MAC_CAP,
        faded: plate(Fill::Flat(0xdddddd), even(0x999999)),
        radius: 0.,
        margin: (4., 5.),
        dialog_margin: 4.,
        focus: None,
    },
    dialog_edge: 0,
    bar: Bar {
        fill: Fill::Stripes(0xf4f4f4, 0xbdbdbd),
        top: None,
        bottom: 0x555555,
        ink: 0,
        label: Some(0xdddddd),
    },
    bar_faded: Bar {
        fill: Fill::Flat(0xdddddd),
        top: None,
        bottom: 0x999999,
        ink: 0x666666,
        label: Some(0xdddddd),
    },
    bar_bold: true,
    header: Strip {
        fill: Fill::Down(&[(0., 0xeeeeee), (1., 0xd4d4d4)]),
        line: 0x777777,
    },
    footer: Strip {
        fill: Fill::Flat(0xdddddd),
        line: 0x777777,
    },
    drawer: Drawer {
        account: Fill::Down(&[(0., 0xeeeeee), (1., 0xd4d4d4)]),
        account_hovered: Fill::Down(&[(0., 0xf4f4f4), (1., 0xdddddd)]),
        line: (1, 0x555555),
        name: 0,
        username: 0x333333,
        fill: 0xffffff,
        edge: 0,
        divider: Some(0x555555),
    },
    rail: Rail {
        track: plate(Fill::Flat(0xcccccc), even(0x888888)),
        thumb: plate(
            Fill::Across(&[(0., 0xddddff), (0.5, 0xaaaadd), (1., 0x8888bb)]),
            even(0x333333),
        ),
        hovered_edge: 0x333333,
        radius: 0.,
        margin: 0.,
    },
    heading: 0,
    groove: 0x999999,
};

const AQUA_EDGE: Sides = [0x8c8c8c, 0x8c8c8c, 0x6e6e6e, 0x8c8c8c];
const AQUA_BLUE: Sides = [0x2f5fa8, 0x2f5fa8, 0x1e4a8c, 0x2f5fa8];
const AQUA_RED: Sides = even(0x9e2a1f);
const AQUA_UP: Fill = gloss(&[
    (0., 0xffffff),
    (0.5, 0xf1f1f1),
    (0.51, 0xe2e2e2),
    (1., 0xf5f5f5),
]);
const AQUA_GEL: Fill = gloss(&[
    (0., 0xd2e4fa),
    (0.5, 0x8db9ee),
    (0.51, 0x5e9ae6),
    (1., 0xa9d0fa),
]);
const AQUA_OFF: Plate = plate(Fill::Flat(0xf2f2f2), even(0xc4c4c4)).ink(0xa6a6a6);

const fn gloss(stops: Stops) -> Fill {
    Fill::Down(stops)
}

macro_rules! bead {
    ($edge:literal, $($stop:expr),+) => {
        plate(
            Fill::Glow(&Glow {
                center: 0.75,
                radius: 0.7,
                focus: (0.5, 0.9),
                stops: &[$($stop),+],
            }),
            even($edge),
        )
    };
}

const AQUA_BEAD: Plate = bead!(0x8a8a8a, (0., 0xf4f4f4), (0.6, 0xbebebe), (1., 0x9c9c9c));
const AQUA_DROP: Plate = Plate {
    width: 0,
    ..plate(
        gloss(&[
            (0., 0xa9cdf6),
            (0.5, 0x6fa3e6),
            (0.51, 0x4f8bdc),
            (1., 0x8dbdf2),
        ]),
        BARE,
    )
};
const AQUA_MARK: Plate = plate(
    gloss(&[
        (0., 0xffffff),
        (0.5, 0xf1f1f1),
        (0.51, 0xe2e2e2),
        (1., 0xf7f7f7),
    ]),
    even(0x8c8c8c),
);

const TAB_UP: Fill = Fill::Down(&[
    (0., 0xffffff),
    (0.5, 0xf1f1f1),
    (0.51, 0xe2e2e2),
    (1., 0xf5f5f5),
]);
const TAB_LIT: Fill = Fill::Down(&[
    (0., 0xffffff),
    (0.5, 0xf7f7f7),
    (0.51, 0xeaeaea),
    (1., 0xfafafa),
]);
const TAB_ON: Fill = Fill::Down(&[
    (0., 0x9bc4f4),
    (0.5, 0x5c97e3),
    (0.51, 0x3f7fd9),
    (1., 0x78acec),
]);

static AQUA: Skin = Skin {
    tabs: Tabs {
        idle: plate(TAB_UP, even(0x8c8c8c)),
        hovered: plate(TAB_LIT, even(0x8c8c8c)),
        chosen: plate(TAB_ON, even(0x8c8c8c)).ink(0xffffff),
        padding: Padding {
            top: 4.,
            right: 15.,
            bottom: 4.,
            left: 15.,
        },
        gap: 0.,
        radius: 11.,
        joined: true,
    },
    button: Button {
        idle: plate(AQUA_UP, AQUA_EDGE).ink(0),
        hovered: plate(
            gloss(&[
                (0., 0xffffff),
                (0.5, 0xf7f7f7),
                (0.51, 0xeaeaea),
                (1., 0xfafafa),
            ]),
            AQUA_EDGE,
        )
        .ink(0),
        pressed: plate(
            gloss(&[
                (0., 0xcfcfcf),
                (0.5, 0xc2c2c2),
                (0.51, 0xb3b3b3),
                (1., 0xd6d6d6),
            ]),
            AQUA_EDGE,
        )
        .ink(0),
        disabled: AQUA_OFF,
    },
    primary: Button {
        idle: plate(AQUA_GEL, AQUA_BLUE).ink(0),
        hovered: plate(
            gloss(&[
                (0., 0xddebfc),
                (0.5, 0x9dc4f2),
                (0.51, 0x6ea6eb),
                (1., 0xb8d9fc),
            ]),
            AQUA_BLUE,
        )
        .ink(0),
        pressed: plate(
            gloss(&[
                (0., 0x9ebfe8),
                (0.5, 0x5c8fd6),
                (0.51, 0x3a74c8),
                (1., 0x7eaee8),
            ]),
            AQUA_BLUE,
        )
        .ink(0),
        disabled: AQUA_OFF,
    },
    danger: Button {
        idle: plate(
            gloss(&[
                (0., 0xf6a89d),
                (0.5, 0xe46a5a),
                (0.51, 0xd44331),
                (1., 0xee7f6e),
            ]),
            AQUA_RED,
        )
        .ink(0xffffff)
        .thick(),
        hovered: plate(
            gloss(&[
                (0., 0xf9b9b0),
                (0.5, 0xea7b6c),
                (0.51, 0xdc5442),
                (1., 0xf2907f),
            ]),
            AQUA_RED,
        )
        .ink(0xffffff)
        .thick(),
        pressed: plate(
            gloss(&[
                (0., 0xd9857a),
                (0.5, 0xc24b3b),
                (0.51, 0xa8301f),
                (1., 0xcc5e4e),
            ]),
            AQUA_RED,
        )
        .ink(0xffffff)
        .thick(),
        disabled: AQUA_OFF,
    },
    button_radius: 11.,
    button_padding: 14.,
    primary_bold: false,
    footer_width: 69.,
    footer_padding: 14.,
    jump: (24., 15.),
    entry_hover: None,
    field: [0x8c8c8c, 0xc2c2c2, 0xc2c2c2, 0xa6a6a6],
    search: [0x8c8c8c, 0xa6a6a6, 0xa6a6a6, 0xa6a6a6],
    search_hover: Some([0x8c8c8c, 0xa6a6a6, 0xa6a6a6, 0xa6a6a6]),
    search_focus: None,
    search_radius: 11.,
    search_padding: 8.,
    compose: [0x8c8c8c, 0xa6a6a6, 0xa6a6a6, 0xa6a6a6],
    selection: color(0xb5d5ff),
    combo: Combo {
        plate: plate(AQUA_UP, AQUA_EDGE),
        radius: 5.,
        padding: 9.,
        drop_width: 19.,
        drop: Button {
            idle: AQUA_DROP,
            hovered: Plate {
                fill: gloss(&[
                    (0., 0xb9d7f8),
                    (0.5, 0x80b0eb),
                    (0.51, 0x5f98e2),
                    (1., 0x9cc6f4),
                ]),
                ..AQUA_DROP
            },
            pressed: AQUA_DROP,
            disabled: AQUA_DROP,
        },
        drop_line: None,
        list_edge: 0xa6a6a6,
        list_filled: true,
    },
    mark: Mark {
        idle: AQUA_MARK,
        hovered: Plate {
            sides: even(0x6e6e6e),
            ..AQUA_MARK
        },
        checked: plate(AQUA_GEL, even(0x2f5fa8)),
        chosen: plate(
            Fill::Glow(&Glow {
                center: 0.5,
                radius: 0.5,
                focus: (0.5, 0.5),
                stops: &[(0., 0), (0.3, 0x1e3a66), (0.36, 0x8db9ee), (1., 0x5e9ae6)],
            }),
            even(0x2f5fa8),
        ),
        side: 14.,
        radius: 3.,
    },
    menu: Menu {
        edge: 0xb5b5b5,
        outer: 5.,
        inset: 1.,
        row: 6.,
        separator: (9., 0xe3e3e3),
        selected: Fill::Down(&[(0., 0x6c9be8), (1., 0x2f68d6)]),
    },
    tooltip: plate(Fill::Flat(0xffffc7), even(0xa6a6a6)).ink(0),
    toast: plate(Fill::Flat(0xf7f7f7), even(0xa6a6a6)).ink(0),
    toast_error: 0xb82a1e,
    caps: Caps {
        close: Button {
            idle: bead!(0xa8352b, (0., 0xffb9a8), (0.55, 0xec5a45), (1., 0xc2301f)),
            hovered: bead!(0xa8352b, (0., 0xffc9bb), (0.55, 0xf26c57), (1., 0xcc3a28)),
            pressed: bead!(0xa8352b, (0., 0xd9826f), (0.55, 0xb83a28), (1., 0x8e2114)),
            disabled: AQUA_BEAD,
        },
        minimize: Button {
            idle: bead!(0xa97a1c, (0., 0xfff0a8), (0.55, 0xf2bb33), (1., 0xc98e12)),
            hovered: bead!(0xa97a1c, (0., 0xfff5c2), (0.55, 0xf6c850), (1., 0xd49a1e)),
            pressed: bead!(0xa97a1c, (0., 0xe2c66e), (0.55, 0xc3911d), (1., 0x946608)),
            disabled: AQUA_BEAD,
        },
        maximize: Button {
            idle: bead!(0x4e8a2c, (0., 0xd6f7b0), (0.55, 0x74c247), (1., 0x4c9a26)),
            hovered: bead!(0x4e8a2c, (0., 0xe2fac6), (0.55, 0x86cf5a), (1., 0x58a830)),
            pressed: bead!(0x4e8a2c, (0., 0xa6d07e), (0.55, 0x4f962a), (1., 0x2f6e12)),
            disabled: AQUA_BEAD,
        },
        other: Button {
            idle: AQUA_BEAD,
            hovered: bead!(0x5e5e5e, (0., 0xf4f4f4), (0.6, 0xbebebe), (1., 0x9c9c9c)),
            pressed: AQUA_BEAD,
            disabled: AQUA_BEAD,
        },
        faded: bead!(0xa6a6a6, (0., 0xf7f7f7), (1., 0xd4d4d4)),
        radius: 7.,
        margin: (3., 4.),
        dialog_margin: 2.,
        focus: None,
    },
    dialog_edge: 0xababab,
    bar: Bar {
        fill: Fill::Down(&[(0., 0xe9e9e9), (0.5, 0xd2d2d2), (1., 0xbdbdbd)]),
        top: Some(0xf7f7f7),
        bottom: 0x8f8f8f,
        ink: 0x262626,
        label: None,
    },
    bar_faded: Bar {
        fill: Fill::Flat(0xededed),
        top: Some(0xf7f7f7),
        bottom: 0xb5b5b5,
        ink: 0x8c8c8c,
        label: None,
    },
    bar_bold: false,
    header: Strip {
        fill: Fill::Down(&[(0., 0xe6e6e6), (1., 0xcfcfcf)]),
        line: 0x8f8f8f,
    },
    footer: Strip {
        fill: Fill::Down(&[(0., 0xe6e6e6), (1., 0xd2d2d2)]),
        line: 0x8f8f8f,
    },
    drawer: Drawer {
        account: Fill::Down(&[(0., 0xe6e6e6), (1., 0xcfcfcf)]),
        account_hovered: Fill::Down(&[(0., 0xededed), (1., 0xd9d9d9)]),
        line: (1, 0x8f8f8f),
        name: 0,
        username: 0x4d4d4d,
        fill: 0xdee4ea,
        edge: 0x8f8f8f,
        divider: Some(0xb5b5b5),
    },
    rail: Rail {
        track: plate(
            Fill::Across(&[(0., 0xc8c8c8), (0.3, 0xe6e6e6), (1., 0xf5f5f5)]),
            even(0xb5b5b5),
        ),
        thumb: plate(
            Fill::Across(&[
                (0., 0xa9cdf6),
                (0.45, 0x6fa3e6),
                (0.5, 0x4f8bdc),
                (1., 0x8dbdf2),
            ]),
            even(0x3f6bb0),
        ),
        hovered_edge: 0x3f6bb0,
        radius: 6.,
        margin: 1.,
    },
    heading: 0x6e7a88,
    groove: 0xc4c4c4,
};
