use super::{Action, Message, Ui};
use iced::{
    Fill, Pixels, Theme, padding,
    widget::{
        container,
        markdown::{Catalog, HeadingLevel, Settings, Text, Uri, Viewer},
        scrollable, span, text,
    },
};

impl Message {
    fn styled(&self, settings: Settings, body: &Text, size: Option<Pixels>) -> Ui<'static> {
        self.block(
            body.spans(settings.style),
            text::Format {
                size,
                ..Default::default()
            },
        )
    }
}

impl<'a> Viewer<'a, Action> for Message {
    fn on_link_click(url: Uri) -> Action {
        Action::Link(url)
    }

    fn paragraph(&self, settings: Settings, body: &Text) -> Ui<'a> {
        self.styled(settings, body, Some(settings.text_size))
    }

    fn heading(
        &self,
        settings: Settings,
        level: &HeadingLevel,
        body: &Text,
        index: usize,
    ) -> Ui<'a> {
        let size = match level {
            HeadingLevel::H1 => settings.h1_size,
            HeadingLevel::H2 => settings.h2_size,
            HeadingLevel::H3 => settings.h3_size,
            HeadingLevel::H4 => settings.h4_size,
            HeadingLevel::H5 => settings.h5_size,
            HeadingLevel::H6 => settings.h6_size,
        };
        let top = if index == 0 {
            Pixels::ZERO
        } else {
            settings.text_size / 2.0
        };
        container(self.styled(settings, body, Some(size)))
            .padding(padding::top(top))
            .into()
    }

    fn image(&self, settings: Settings, _: &Uri, _: &str, alt: &Text) -> Ui<'a> {
        container(self.styled(settings, alt, None))
            .padding(settings.spacing.0)
            .class(Theme::code_block())
            .into()
    }

    fn code_block(&self, settings: Settings, _: Option<&str>, code: &str, _: &[Text]) -> Ui<'a> {
        let size = settings.code_size;
        let code = self.block(
            [span(code.strip_suffix('\n').unwrap_or(code).to_owned())].into(),
            text::Format {
                size: Some(size),
                font: Some(settings.style.code_block_font),
                ..Default::default()
            },
        );
        let bar = scrollable::Scrollbar::default()
            .width(size / 2)
            .scroller_width(size / 2);
        container(
            scrollable(container(code).padding(size))
                .direction(scrollable::Direction::Horizontal(bar)),
        )
        .width(Fill)
        .padding(size / 4)
        .class(Theme::code_block())
        .into()
    }
}
