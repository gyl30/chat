use super::{
    CaptureAction,
    board::{Board, Input, Request},
    surface::ACCENT,
};
use crate::{Action, kit::Kit, view::Ui};
use chat_ui_media::annotation::{COLORS, Tool};
use iced::{
    Center, Color, Font, border,
    widget::{button, column, container, row, space, svg, text},
    window,
};

const INK: Color = Color::from_rgb8(0x1f, 0x23, 0x29);
const SIDE: f32 = 31.;

macro_rules! capture_icon {
    ($name:literal) => {
        include_bytes!(concat!("../../../../qt/screenshot/icons/", $name, ".svg"))
    };
}

const TOOLS: [(Tool, &[u8], &str); 6] = [
    (Tool::Rectangle, capture_icon!("rectangle"), "矩形"),
    (Tool::Ellipse, capture_icon!("ellipse"), "椭圆"),
    (Tool::Arrow, capture_icon!("arrow"), "箭头"),
    (Tool::Pen, capture_icon!("pen"), "画笔"),
    (Tool::Mosaic, capture_icon!("mosaic"), "马赛克"),
    (Tool::Text, capture_icon!("text"), "文字"),
];

fn icon<'a>(bytes: &'static [u8], color: Color) -> Ui<'a> {
    svg(svg::Handle::from_memory(bytes))
        .width(20)
        .height(20)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

/// 色块和粗细圆点。
fn swatch<'a>(color: Color, side: f32, radius: f32) -> Ui<'a> {
    container(space::horizontal())
        .width(side)
        .height(side)
        .style(move |_| {
            container::background(color).border(
                border::rounded(radius)
                    .width(1)
                    .color(Color::BLACK.scale_alpha(60. / 255.)),
            )
        })
        .into()
}

fn divider<'a>() -> Ui<'a> {
    container(space::horizontal())
        .width(1)
        .height(20)
        .style(|_| container::background(Color::from_rgb8(0xd9, 0xdd, 0xe3)))
        .into()
}

fn face(status: button::Status, idle: Option<Color>, hovered: Color) -> button::Style {
    let hovering = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: (if hovering { Some(hovered) } else { idle }).map(Into::into),
        border: border::rounded(4),
        ..button::Style::default()
    }
}

fn item<'a>(
    kit: Kit,
    content: Ui<'a>,
    hint: &'a str,
    checked: bool,
    action: Option<CaptureAction>,
) -> Ui<'a> {
    let checked_face = Color::from_rgb8(0xdc, 0xe6, 0xf7);
    let control = button(container(content).center(SIDE))
        .padding(0)
        .on_press_maybe(action.map(Action::Capture))
        .style(move |_, status| {
            let hovered = if checked {
                checked_face
            } else {
                Color::from_rgb8(0xee, 0xf2, 0xf8)
            };
            face(status, checked.then_some(checked_face), hovered)
        });
    kit.tooltip(control, hint)
}

/// 工具栏的颜色固定，不随主题变化。
pub fn view<'a>(kit: Kit, board: &Board, window: window::Id) -> Ui<'a> {
    let input = |input| Some(CaptureAction::Board(window, input));
    let request = |request| Some(CaptureAction::Request(window, request));
    let mut tools = row![].spacing(2).align_y(Center);
    for (tool, bytes, hint) in TOOLS {
        let checked = board.tool == Some(tool);
        let action = input(Input::Tool(tool));
        tools = tools.push(item(kit, icon(bytes, INK), hint, checked, action));
    }
    let undo = board.can_undo();
    let undo_ink = if undo {
        INK
    } else {
        Color::from_rgb8(0x8f, 0x91, 0x94)
    };
    let finish = button(
        container(
            row![
                icon(capture_icon!("finish"), Color::WHITE),
                text("完成")
                    .size(12)
                    .font(Font::DEFAULT)
                    .color(Color::WHITE)
            ]
            .spacing(2)
            .align_y(Center),
        )
        .width(79)
        .center_y(SIDE)
        .padding(iced::padding::left(12)),
    )
    .padding(0)
    .on_press_maybe(request(Request::Finish).map(Action::Capture))
    .style(|_, status| face(status, Some(ACCENT), Color::from_rgb8(0x21, 0x5b, 0xbc)));
    let tools = tools
        .push(divider())
        .push(item(
            kit,
            icon(capture_icon!("undo"), undo_ink),
            "撤销 (Ctrl+Z)",
            false,
            undo.then(|| input(Input::Undo)).flatten(),
        ))
        .push(item(
            kit,
            icon(capture_icon!("save"), INK),
            "保存 (Ctrl+S)",
            false,
            request(Request::Save),
        ))
        .push(item(
            kit,
            icon(capture_icon!("copy"), INK),
            "复制 (Ctrl+C)",
            false,
            request(Request::Copy),
        ))
        .push(divider())
        .push(item(
            kit,
            icon(capture_icon!("close"), INK),
            "退出 (Esc)",
            false,
            request(Request::Cancel),
        ))
        .push(kit.tooltip(finish, "完成 (Enter)"));
    let mut rows = column![tools].spacing(4);
    if board.style_shown() {
        let mut styles = row![].spacing(2).align_y(Center);
        for size in 0..3 {
            let side = 4. + size as f32 * 3.;
            let checked = board.style.size == size;
            let action = input(Input::Size(size));
            styles = styles.push(item(
                kit,
                swatch(INK, side, side / 2.),
                "粗细",
                checked,
                action,
            ));
        }
        styles = styles.push(divider());
        for (index, [r, g, b]) in COLORS.into_iter().enumerate() {
            let checked = board.style.color == index;
            let action = input(Input::Color(index));
            let color = Color::from_rgb8(r, g, b);
            styles = styles.push(item(kit, swatch(color, 14., 2.), "颜色", checked, action));
        }
        rows = rows.push(styles);
    }
    // Qt 的 1 像素描边一半压在白底上，一半露出截图，因此描边是半透明的底色。
    let body = container(rows)
        .padding(5)
        .style(|_| container::background(Color::WHITE).border(border::rounded(5)));
    container(body)
        .padding(1)
        .style(|_| {
            container::background(Color::from_rgba8(186, 186, 186, 0.58)).border(border::rounded(6))
        })
        .into()
}
