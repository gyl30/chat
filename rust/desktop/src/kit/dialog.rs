use super::{Effect, Kit, Look, Size, Ui, animate, icon, press, shade::Shade, skin::color};
use crate::{Action, App, Dialog, appearance::rgb, view::margins};
use iced::{
    Center, Fill, Length, Padding, Rectangle, Task,
    advanced::widget::{
        Id, Operation, operate,
        operation::{Focusable, focusable, scope, then},
    },
    border,
    widget::{Column, column, container, mouse_area, opaque, operation, row, space, stack},
};

/// 最上层弹窗的容器名称，Tab 只在它里面移动。
pub const TOP: &str = "dialog";
/// QDialogButtonBox 中按钮的最小宽度。
const CHOICE_WIDTH: f32 = 73.;
const PROMPT: &str = "prompt";

/// 危险操作前的确认。
#[derive(Clone, Debug)]
pub struct Confirm {
    pub title: String,
    pub text: String,
    pub action: String,
    pub cancel: String,
    pub then: Box<Action>,
}

impl Confirm {
    pub(crate) fn new(
        title: impl Into<String>,
        text: impl Into<String>,
        action: impl Into<String>,
        then: Action,
    ) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            action: action.into(),
            cancel: "取消".into(),
            then: Box::new(then),
        }
    }
}

/// 只有一个输入框的弹窗，用于重命名等操作。
#[derive(Clone, Debug)]
pub struct Prompt {
    pub title: String,
    pub label: String,
    pub value: String,
    pub then: fn(i64, String) -> Action,
    /// 原样传给 `then`，通常是会话或分组的编号。
    pub subject: i64,
}

impl PartialEq for Confirm {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title && self.text == other.text
    }
}

impl PartialEq for Prompt {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title && self.subject == other.subject
    }
}

/// 弹窗打开时让输入框失去焦点，避免键盘输入落到被遮住的内容上。
pub(crate) fn unfocus() -> Task<Action> {
    operate(focusable::unfocus())
}

impl Kit {
    /// 弹窗外框：圆角、描边、阴影和内容。
    pub(crate) fn dialog_box<'a>(
        self,
        content: impl Into<Ui<'a>>,
        width: impl Into<Length>,
        height: impl Into<Length>,
    ) -> Ui<'a> {
        let c = self.colors();
        let popup = &self.metrics().popup;
        let radius = self.metrics().radius.dialog;
        let edge = match self.classic() {
            Some(skin) => color(skin.dialog_edge),
            None => rgb(c.border),
        };
        let shade = Shade {
            color: rgb(c.shadow).scale_alpha(self.skin.opacity.popup_shadow),
            offset: popup.shadow_offset.into(),
            blur: f32::from(popup.shadow_blur) * 2.,
            radius: radius.into(),
        };
        let panel = container(content)
            .width(width)
            .height(height)
            .clip(true)
            .style(move |_| {
                container::background(rgb(c.panel))
                    .border(border::rounded(radius).width(1).color(edge))
            });
        shade.behind(panel)
    }

    /// 弹窗标题栏，拖动标题可以移动窗口。标题和关闭按钮的位置由主题决定。
    pub(crate) fn dialog_title<'a>(self, title: impl Into<String>, back: Option<Action>) -> Ui<'a> {
        if back.is_some() {
            return self.titled(title, back.map(|back| (back, "返回")), "关闭");
        }
        let sizes = &self.metrics().dialog;
        let height = f32::from(sizes.close_button);
        self.named(
            None,
            title.into(),
            margins(sizes.title_margins),
            height,
            "关闭",
        )
    }

    /// 带返回按钮的弹窗和设置首页的标题栏。
    pub(crate) fn titled<'a>(
        self,
        title: impl Into<String>,
        back: Option<(Action, &'a str)>,
        close: &'a str,
    ) -> Ui<'a> {
        let sizes = &self.metrics().setting;
        let leading = back.map(|(back, hint)| {
            let icon = self.metrics().icon.action;
            let button = self.tool(
                icon!("back"),
                sizes.header_button,
                icon,
                Look::Back,
                hint,
                Some(back),
            );
            let gap = space::horizontal().width(f32::from(sizes.header_spacing));
            row![button, gap].into()
        });
        let height = f32::from(sizes.header_button);
        self.named(
            leading,
            title.into(),
            margins(sizes.header_margins),
            height,
            close,
        )
    }

    fn named<'a>(
        self,
        leading: Option<Ui<'a>>,
        title: String,
        padding: Padding,
        height: f32,
        close: &'a str,
    ) -> Ui<'a> {
        let size = if self.classic().is_some() {
            Size::Title
        } else {
            Size::Display
        };
        let label = self.bar_label(title, size);
        self.bar(leading, label, padding, height, close)
    }

    /// 标题栏上的文字，字重和颜色由主题决定。
    pub(crate) fn bar_text<'a>(self, title: String, size: Size) -> iced::widget::Text<'a> {
        let text = if self.classic().is_none_or(|skin| skin.bar_bold) {
            self.semibold(title, size)
        } else {
            self.text(title, size)
        }
        .wrapping(iced::widget::text::Wrapping::None);
        match self.title_strip() {
            Some(strip) => text.color(color(strip.ink)),
            None => text,
        }
    }

    /// 标题栏里的单行标题，是否居中由主题决定。
    pub(crate) fn bar_label<'a>(self, title: String, size: Size) -> Ui<'a> {
        let empty = title.is_empty();
        let mut label = container(self.bar_text(title, size)).clip(true);
        if !self.metrics().title_bar.center_title {
            return label.width(Fill).into();
        }
        if !empty {
            label = label.padding([0, 8]);
            if let Some(shade) = self.title_strip().and_then(|strip| strip.label) {
                label = label.style(move |_| container::background(color(shade)));
            }
        }
        row![space::horizontal(), label, space::horizontal()].into()
    }

    fn title_strip(self) -> Option<super::skin::Bar> {
        self.classic()
            .map(|skin| if self.faded { skin.bar_faded } else { skin.bar })
    }

    /// 标题位置放任意内容的标题栏，`leading` 是返回按钮。
    pub(crate) fn title_bar<'a>(
        self,
        leading: Option<Ui<'a>>,
        title: Ui<'a>,
        padding: Padding,
        height: f32,
    ) -> Ui<'a> {
        self.bar(leading, title, padding, height, "关闭")
    }

    fn bar<'a>(
        self,
        leading: Option<Ui<'a>>,
        title: Ui<'a>,
        padding: Padding,
        height: f32,
        close: &'a str,
    ) -> Ui<'a> {
        let sizes = self.metrics();
        let mut line = row![].align_y(Center);
        if sizes.title_bar.close_left {
            line = line.push(self.close_button(close));
        }
        line = line.push(leading).push(title);
        if !sizes.title_bar.close_left {
            line = line.push(self.close_button(close));
        }
        let line = container(line.padding(padding));
        let bar: Ui<'a> = match self.title_strip() {
            Some(strip) => {
                let corner = f32::from(sizes.radius.dialog);
                press(line.height(
                    height.max(self.line(Size::Title).ceil()) + padding.top + padding.bottom,
                ))
                .width(Fill)
                .skip_focus()
                .paint(move |_, _| strip.face(corner))
                .into()
            }
            None => line.into(),
        };
        mouse_area(bar)
            .on_press(Action::Frame(crate::frame::Control::Drag))
            .into()
    }

    pub(crate) fn close_button<'a>(self, hint: &'a str) -> Ui<'a> {
        self.tool(
            icon!("close"),
            self.metrics().dialog.close_button,
            self.metrics().icon.action,
            Look::Close,
            hint,
            Some(Action::Close),
        )
    }

    /// 普通弹窗：标题栏加内容，高度随内容变化。
    pub(crate) fn dialog<'a>(
        self,
        title: impl Into<String>,
        width: u16,
        content: impl Into<Ui<'a>>,
    ) -> Ui<'a> {
        self.dialog_box(
            column![self.dialog_title(title, None), content.into()],
            f32::from(width),
            Length::Shrink,
        )
    }

    /// 列表弹窗：固定宽高，内容填满，底部是可选的文字按钮。
    pub(crate) fn list_dialog<'a>(
        self,
        title: impl Into<String>,
        height: f32,
        content: impl Into<Ui<'a>>,
        footer: Vec<Ui<'a>>,
    ) -> Ui<'a> {
        let sizes = &self.metrics().dialog;
        let mut body = column![
            self.dialog_title(title, None),
            container(content).width(Fill).height(Fill)
        ];
        if !footer.is_empty() {
            let mut line = row![].spacing(f32::from(sizes.list_footer_spacing));
            for (index, button) in footer.into_iter().enumerate() {
                line = line.push(button);
                if index == 0 {
                    line = line.push(space::horizontal());
                }
            }
            body = body.push(line.padding(margins(sizes.list_footer_margins)));
        }
        self.dialog_box(
            body.padding(margins(sizes.list_margins)),
            f32::from(sizes.narrow_width),
            height,
        )
    }

    /// 弹窗内容的标准留白和行距。
    pub(crate) fn dialog_body<'a>(self, content: Column<'a, Action>) -> Column<'a, Action> {
        let sizes = &self.metrics().dialog;
        content
            .spacing(f32::from(sizes.spacing))
            .padding(f32::from(sizes.padding))
    }

    /// 对应 QDialogButtonBox：按钮右对齐并有相同的最小宽度。
    pub(crate) fn choices<'a>(self, buttons: [super::Press<'a>; 2]) -> Ui<'a> {
        row![space::horizontal()]
            .extend(buttons.map(|button| button.width(CHOICE_WIDTH).into()))
            .spacing(6)
            .into()
    }

    /// 右对齐的按钮行。
    pub(crate) fn button_row<'a>(self, buttons: Vec<Ui<'a>>) -> Ui<'a> {
        row![space::horizontal()]
            .extend(buttons)
            .spacing(f32::from(self.metrics().dialog.spacing))
            .align_y(Center)
            .into()
    }
}

/// 把焦点移到第几个控件。
struct FocusAt {
    target: usize,
    seen: usize,
}

impl Operation<Action> for FocusAt {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Action>)) {
        visit(self);
    }

    fn focusable(&mut self, _: Option<&Id>, _: Rectangle, state: &mut dyn Focusable) {
        if self.seen == self.target {
            state.focus();
        } else {
            state.unfocus();
        }
        self.seen += 1;
    }
}

fn next(count: focusable::Count) -> FocusAt {
    let target = count.focused.map_or(0, |at| (at + 1) % count.total.max(1));
    FocusAt { target, seen: 0 }
}

fn previous(count: focusable::Count) -> FocusAt {
    let from = count.focused.filter(|&at| at > 0).unwrap_or(count.total);
    FocusAt {
        target: from.saturating_sub(1),
        seen: 0,
    }
}

impl App {
    /// 打开弹窗或抽屉时，Tab 只在最上层弹窗内移动。
    pub(crate) fn move_focus(&self, backwards: bool) -> Task<Action> {
        let area = if !self.in_chat() {
            TOP
        } else if self.sidebar.drawer_open() {
            crate::sidebar::DRAWER
        } else if backwards {
            return operation::focus_previous();
        } else {
            return operation::focus_next();
        };
        let step = if backwards { previous } else { next };
        operate(scope(Id::new(area), then(focusable::count(), step)))
    }

    /// Qt 列表弹窗的高度：窗口高度的五分之四，限制在主题给定的范围内。
    pub(crate) fn list_height(&self) -> f32 {
        let sizes = &self.skin().metrics.dialog;
        (self.window.height * 0.8)
            .floor()
            .clamp(sizes.list_min_height.into(), sizes.list_max_height.into())
    }

    pub(crate) fn dialog(&self) -> Option<&Dialog> {
        self.dialogs.last()
    }

    pub(crate) fn in_chat(&self) -> bool {
        self.dialogs.is_empty()
    }

    /// 打开弹窗。同一个弹窗不会叠加两次。
    pub(crate) fn push_dialog(&mut self, dialog: Dialog) {
        self.popup = None;
        self.floating = None;
        if self.dialog() != Some(&dialog) {
            self.dialogs.push(dialog);
        }
        let duration = self.motion(super::STANDARD);
        self.shade.go(true, duration);
        self.zoom = Default::default();
        self.zoom.go(true, duration);
    }

    pub(crate) fn pop_dialog(&mut self) {
        self.dialogs.pop();
        self.settle_dialogs();
    }

    /// 关闭指定的弹窗，它可能已经被别的弹窗盖住。
    pub(crate) fn remove_dialog(&mut self, dialog: &Dialog) {
        self.dialogs.retain(|open| open != dialog);
        self.settle_dialogs();
    }

    /// 关闭指定的弹窗和叠在它上面的弹窗。
    pub(crate) fn close_from(&mut self, dialog: &Dialog) {
        if let Some(at) = self.dialogs.iter().position(|open| open == dialog) {
            self.dialogs.truncate(at);
            self.settle_dialogs();
        }
    }

    pub(crate) fn close_dialogs(&mut self) {
        self.dialogs.clear();
        self.settle_dialogs();
    }

    fn settle_dialogs(&mut self) {
        self.popup = None;
        if self.dialogs.is_empty() {
            self.shade.go(false, self.motion(super::FAST));
        }
    }

    /// 工作区、下层弹窗、遮罩和最上层弹窗。
    pub(crate) fn with_dialogs<'a>(&'a self, workspace: Ui<'a>) -> Ui<'a> {
        let kit = self.kit();
        let place = |view: Ui<'a>| -> Ui<'a> {
            container(mouse_area(opaque(view)).interaction(iced::mouse::Interaction::Idle))
                .padding(f32::from(kit.metrics().popup.margin))
                .center(Fill)
                .into()
        };
        let mut layers = stack![workspace].width(Fill).height(Fill);
        let (top, lower) = match self.dialogs.split_last() {
            Some((top, lower)) => (Some(top), lower),
            None => (None, &[][..]),
        };
        self.behind.set(true);
        for dialog in lower {
            let view = place(self.dialog_view(dialog));
            layers = layers.push(animate(view, super::Fade::opened(), Effect::Zoom));
        }
        self.behind.set(false);
        if self.shade.visible() {
            let shade = self.shade;
            let color = rgb(kit.colors().scrim);
            let alpha = kit.skin.opacity.scrim;
            let scrim = container(space::horizontal())
                .width(Fill)
                .height(Fill)
                .style(move |_| container::background(color.scale_alpha(alpha * shade.value())));
            let scrim = opaque(mouse_area(scrim).on_press(Action::Close));
            layers = layers.push(animate(scrim, shade, Effect::Fade));
        }
        if let Some(top) = top {
            let view = place(self.dialog_view(top));
            layers = layers.push(
                container(animate(view, self.zoom, Effect::Zoom))
                    .id(TOP)
                    .width(Fill)
                    .height(Fill),
            );
        }
        layers.into()
    }

    pub(crate) fn confirm_view<'a>(&self, confirm: &'a Confirm) -> Ui<'a> {
        let kit = self.kit();
        let padding = f32::from(kit.metrics().dialog.padding);
        let line = |text| kit.width(text, Size::Body, kit.regular_font()).ceil();
        let text = line(confirm.text.as_str()).min(CONFIRM_WIDTH - CONFIRM_LEFT - padding);
        let buttons = row![
            space::horizontal(),
            kit.box_button(confirm.action.as_str(), Look::Danger)
                .on_press(Action::Accept),
            kit.box_button(confirm.cancel.as_str(), Look::Plain)
                .id("cancel")
                .on_press(Action::Close),
        ]
        .spacing(BOX_SPACING);
        let body = column![
            container(kit.text(confirm.text.as_str(), Size::Body))
                .padding(Padding::ZERO.left(CONFIRM_LEFT - padding)),
            buttons
        ]
        .spacing(padding)
        .padding(padding);
        kit.dialog_box(
            column![kit.dialog_title(confirm.title.as_str(), None), body],
            CONFIRM_LEFT + text + padding,
            Length::Shrink,
        )
    }

    pub(crate) fn prompt_view<'a>(&self, prompt: &'a Prompt) -> Ui<'a> {
        let kit = self.kit();
        let field = kit
            .input("", &prompt.value)
            .id(PROMPT)
            .on_input(Action::EditPrompt)
            .on_submit(Action::SubmitPrompt);
        kit.question(
            &prompt.title,
            &prompt.label,
            field,
            0.,
            Action::SubmitPrompt,
        )
    }

    /// 输入框打开后立即可以输入，原有内容处于选中状态。
    pub(crate) fn focus_prompt() -> Task<Action> {
        operation::focus(PROMPT).chain(operation::select_all(PROMPT))
    }
}

/// 以下尺寸来自 Qt 默认样式的消息框和输入对话框，不受主题影响。
const CONFIRM_WIDTH: f32 = 500.;
const CONFIRM_LEFT: f32 = 51.;
/// QDialogButtonBox 中按钮的间隔，以及为图标留出的宽度。
const BOX_SPACING: f32 = 6.;
const BOX_ICON: f32 = 20.;
const QUESTION_MARGIN: f32 = 8.;
const QUESTION_SPACING: f32 = 6.;
const QUESTION_BUTTON: f32 = 74.;

impl Kit {
    /// Qt 放在 QDialogButtonBox 里的按钮，比普通按钮宽。
    pub(crate) fn box_button<'a>(self, label: &'a str, look: Look) -> super::Press<'a> {
        let font = if self.semibold_look(look) {
            self.semibold_font()
        } else {
            self.regular_font()
        };
        let edges = self.button_padding(look) + self.button_border(look);
        let width = self.width(label, Size::Body, font).ceil() + 2. * edges + BOX_ICON;
        self.button(label, look).width(width)
    }

    /// 说明、一个输入控件、确定和取消，宽度由内容决定。
    pub(crate) fn question<'a>(
        self,
        title: &'a str,
        label: &'a str,
        field: impl Into<Ui<'a>>,
        field_width: f32,
        submit: Action,
    ) -> Ui<'a> {
        let button = |text, action| {
            self.button(text, Look::Plain)
                .width(QUESTION_BUTTON)
                .on_press(action)
        };
        let width = field_width
            .max(2. * QUESTION_BUTTON + QUESTION_SPACING)
            .max(self.width(label, Size::Body, self.regular_font()).ceil());
        let buttons = row![
            space::horizontal(),
            button("确定", submit),
            button("取消", Action::Close)
        ]
        .spacing(QUESTION_SPACING);
        let body = column![self.text(label, Size::Body), field.into(), buttons]
            .spacing(QUESTION_SPACING)
            .padding(QUESTION_MARGIN);
        self.dialog_box(
            column![self.dialog_title(title, None), body],
            width + 2. * QUESTION_MARGIN + 2.,
            Length::Shrink,
        )
    }

    /// 弹窗开头的圆形图标、说明和提示。
    pub(crate) fn intro<'a>(
        self,
        icon: super::Glyph,
        text: impl iced::widget::text::IntoFragment<'a>,
        hint: &'a str,
        error: bool,
    ) -> Ui<'a> {
        let c = self.colors();
        let sizes = &self.metrics().dialog;
        let radius = self.metrics().radius.intro_icon;
        let badge = container(self.glyph(icon, sizes.intro_icon, rgb(c.accent)))
            .center(f32::from(sizes.intro_circle))
            .style(move |_| container::background(rgb(c.subtle)).border(border::rounded(radius)));
        let gap = f32::from(sizes.intro_spacing);
        let mut content = column![
            container(badge).padding(Padding::ZERO.bottom(gap)),
            self.semibold(text, Size::Title)
                .color(rgb(if error { c.danger } else { c.text }))
                .align_x(Center)
        ]
        .width(Fill)
        .align_x(Center)
        .spacing(gap)
        .padding(margins(sizes.intro_margins));
        if !hint.is_empty() {
            content = content.push(self.secondary(hint, Size::Meta).align_x(Center));
        }
        content.into()
    }
}
