use super::{Face, Ui};
use crate::Action;
use iced::{
    Color, Element, Event, Length, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        graphics::text::Paragraph,
        layout::{Limits, Node},
        mouse, overlay, renderer,
        widget::{Operation, Tree},
    },
    widget::{TextInput, text_input},
};

/// 给输入框补上四边颜色不同的边框。获得焦点时边框是单色，由输入框自己画。
pub(super) struct Rim<'a> {
    pub input: TextInput<'a, Action>,
    pub radius: f32,
    pub idle: [Color; 4],
    pub hovered: [Color; 4],
}

impl Widget<Action, iced::Theme, iced::Renderer> for Rim<'_> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.input.tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.input.state()
    }

    fn diff(&self, tree: &mut Tree) {
        self.input.diff(tree);
    }

    fn size(&self) -> Size<Length> {
        Widget::size(&self.input)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &iced::Renderer, limits: &Limits) -> Node {
        Widget::layout(&mut self.input, tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.input.operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Action>,
        viewport: &Rectangle,
    ) {
        self.input.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        Widget::draw(
            &self.input,
            tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if tree
            .state
            .downcast_ref::<text_input::State<Paragraph>>()
            .is_focused()
        {
            return;
        }
        let sides = if cursor.is_over(layout.bounds()) {
            self.hovered
        } else {
            self.idle
        };
        Face {
            border: iced::border::rounded(self.radius),
            ..Face::default()
        }
        .edged(sides)
        .draw(renderer, layout.bounds());
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.input
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Action, iced::Theme, iced::Renderer>> {
        self.input
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

impl<'a> From<Rim<'a>> for Ui<'a> {
    fn from(rim: Rim<'a>) -> Self {
        Element::new(rim)
    }
}

/// 单行输入框，由 `Kit::input` 创建。
pub struct Input<'a>(pub(super) Rim<'a>);

impl<'a> Input<'a> {
    /// 使用 iced 输入框自己的设置，例如宽度和密码遮挡。
    pub(crate) fn with(
        mut self,
        change: impl FnOnce(TextInput<'a, Action>) -> TextInput<'a, Action>,
    ) -> Self {
        self.0.input = change(self.0.input);
        self
    }

    pub(crate) fn id(self, id: impl Into<iced::advanced::widget::Id>) -> Self {
        self.with(|input| input.id(id))
    }

    pub(crate) fn on_input(self, action: impl Fn(String) -> Action + 'a) -> Self {
        self.with(|input| input.on_input(action))
    }

    pub(crate) fn on_submit(self, action: Action) -> Self {
        self.with(|input| input.on_submit(action))
    }
}

impl<'a> From<Input<'a>> for Ui<'a> {
    fn from(input: Input<'a>) -> Self {
        input.0.into()
    }
}
