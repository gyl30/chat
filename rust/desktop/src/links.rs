mod markdown;
mod selectable;
use super::*;
use crate::kit::{Look, Size, Ui};
use chat_ui_media::rich_text::{RichText, open_link, public_url};
use iced::widget::{column, span, text};
use std::sync::Arc;

pub(crate) struct Message {
    pub id: i64,
    pub on_click: Action,
}

impl Message {
    pub(crate) fn plain(&self, body: &str, font: &'static chat_theme::Font) -> Ui<'static> {
        let family = appearance::text_font(font);
        let line_height =
            text::LineHeight::Absolute(iced::Pixels((f32::from(font.body) * 1.5).floor()));
        let parsed = RichText::parse(body, false);
        let spans = parsed
            .runs
            .into_iter()
            .map(|r| {
                let piece = span(r.text);
                if let Some(index) = r.style.link {
                    piece.underline(true).link(parsed.links[index].clone())
                } else {
                    piece
                }
            })
            .collect();
        self.block(
            spans,
            text::Format {
                size: Some(iced::Pixels(f32::from(font.body))),
                font: Some(family),
                line_height,
                ..Default::default()
            },
        )
    }

    fn block(
        &self,
        spans: Arc<[text::Span<'static, String>]>,
        format: text::Format<iced::Font>,
    ) -> Ui<'static> {
        Element::new(selectable::Selectable {
            id: self.id,
            on_click: self.on_click.clone(),
            spans,
            format,
        })
    }
}

impl App {
    pub fn review_link(&mut self, raw: String) {
        if !self.timeline.selection.is_empty() {
            return;
        }
        if let Some(url) = public_url(&raw) {
            self.push_dialog(Dialog::Link(url))
        } else {
            self.fail("只能打开 HTTP 或 HTTPS 链接")
        }
    }

    pub fn visit_link(&mut self) -> Task<Action> {
        let Some(Dialog::Link(url)) = self.dialog().cloned() else {
            return Task::none();
        };
        self.pop_dialog();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || open_link(&url))
                    .await
                    .unwrap_or(false)
            },
            Action::Visited,
        )
    }

    pub fn link_dialog<'a>(&self, url: &'a str) -> Ui<'a> {
        let kit = self.kit();
        kit.dialog(
            "打开链接",
            kit.metrics().dialog.narrow_width,
            kit.dialog_body(column![
                kit.text(url, Size::Body),
                kit.button_row(vec![
                    kit.button("复制地址", Look::Plain)
                        .on_press(Action::Copy(url.into()))
                        .into(),
                    kit.button("打开链接", Look::Primary)
                        .on_press(Action::Visit)
                        .into(),
                ])
            ]),
        )
    }
}
