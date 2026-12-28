mod markdown;
mod selectable;
use super::*;
use crate::view::{Ui, btn, heading, link};
use chat_ui_media::rich_text::{RichText, open_link, public_url};
use iced::{
    Center, Fill,
    widget::{column, container, row, span, text},
};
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
            self.destination = Some(url)
        } else {
            self.info = "只能打开 HTTP 或 HTTPS 链接".into()
        }
    }

    pub fn visit_link(&mut self) -> Task<Action> {
        let Some(url) = self.destination.take() else {
            return Task::none();
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || open_link(&url))
                    .await
                    .unwrap_or(false)
            },
            Action::Visited,
        )
    }

    pub fn link_dialog(&self) -> Option<Ui<'_>> {
        let url = self.destination.as_ref()?;
        Some(
            container(
                column![
                    heading("在默认浏览器打开此链接？"),
                    text(url).size(16),
                    row![
                        link("取消", Action::Dismiss),
                        link("复制地址", Action::Copy(url.clone())),
                        btn("打开链接", Action::Visit)
                    ]
                    .spacing(8)
                    .align_y(Center)
                ]
                .spacing(16)
                .max_width(510),
            )
            .center(Fill)
            .into(),
        )
    }
}
