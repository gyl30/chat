use super::Kit;
use crate::appearance::rgb;
use chat_theme::Rgb;
use iced::{
    Pixels,
    widget::text::{self, LineHeight, Text},
};
use std::{cell::RefCell, collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Meta,
    Body,
    Title,
    Large,
    Display,
}

/// Qt 按字体的上伸部和下伸部决定行高，Noto Sans CJK 为 1.448 倍字号。
const LINE: f32 = 1.448;

impl Kit {
    pub(crate) fn px(self, size: Size) -> f32 {
        let font = &self.metrics().font;
        f32::from(match size {
            Size::Small => font.small,
            Size::Meta => font.meta,
            Size::Body => font.body,
            Size::Title => font.title,
            Size::Large => font.large,
            Size::Display => font.display,
        })
    }

    pub(crate) fn line(self, size: Size) -> f32 {
        (self.px(size) * LINE).round()
    }

    pub(crate) fn regular_font(self) -> iced::Font {
        crate::appearance::font(self.skin, self.metrics().weight.regular)
    }

    pub(crate) fn semibold_font(self) -> iced::Font {
        crate::appearance::font(self.skin, self.metrics().weight.semibold)
    }

    pub(crate) fn text<'a>(self, value: impl text::IntoFragment<'a>, size: Size) -> Text<'a> {
        Text::new(value)
            .size(self.px(size))
            .line_height(LineHeight::Absolute(Pixels(self.line(size))))
            .font(self.regular_font())
    }

    pub(crate) fn semibold<'a>(self, value: impl text::IntoFragment<'a>, size: Size) -> Text<'a> {
        self.text(value, size).font(self.semibold_font())
    }

    pub(crate) fn tinted<'a>(
        self,
        value: impl text::IntoFragment<'a>,
        size: Size,
        color: Rgb,
    ) -> Text<'a> {
        self.text(value, size).color(rgb(color))
    }

    pub(crate) fn secondary<'a>(self, value: impl text::IntoFragment<'a>, size: Size) -> Text<'a> {
        self.tinted(value, size, self.colors().text_secondary)
    }

    pub(crate) fn muted<'a>(self, value: impl text::IntoFragment<'a>, size: Size) -> Text<'a> {
        self.tinted(value, size, self.colors().text_muted)
    }

    /// 单行文字的实际宽度，用来决定菜单宽度和省略位置。
    pub(crate) fn width(self, value: &str, size: Size, font: iced::Font) -> f32 {
        use iced::advanced::{
            graphics::text::Paragraph,
            text::{Alignment, Paragraph as _, Shaping, Text, Wrapping},
        };
        Paragraph::with_text(Text {
            content: value,
            bounds: iced::Size::INFINITE,
            size: self.px(size).into(),
            line_height: LineHeight::Relative(LINE),
            font,
            align_x: Alignment::Default,
            align_y: iced::alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping: Wrapping::None,
        })
        .min_bounds()
        .width
    }

    /// 单行放不下时在末尾省略，宽度按像素计算，与 Qt 的 elidedText 一致。
    pub(crate) fn elide(self, value: &str, size: Size, font: iced::Font, width: f32) -> String {
        // 列表每次重画都会对每一行求同样的结果。
        type Key = (String, u32, u32, iced::Font);
        thread_local! {
            static SEEN: RefCell<HashMap<Key, String>> = RefCell::default();
        }
        let key = (
            value.to_owned(),
            self.px(size).to_bits(),
            width.to_bits(),
            font,
        );
        if let Some(known) = SEEN.with_borrow(|seen| seen.get(&key).cloned()) {
            return known;
        }
        let shown = self.elided(value, size, font, width);
        SEEN.with_borrow_mut(|seen| {
            if seen.len() >= 4096 {
                seen.clear();
            }
            seen.insert(key, shown.clone());
        });
        shown
    }

    fn elided(self, value: &str, size: Size, font: iced::Font, width: f32) -> String {
        use unicode_segmentation::UnicodeSegmentation;
        let value = value.replace(['\n', '\r', '\t'], " ");
        if self.width(&value, size, font) <= width {
            return value;
        }
        let ends: Vec<usize> = value
            .grapheme_indices(true)
            .map(|(at, part)| at + part.len())
            .collect();
        let fits = |end: &usize| self.width(&format!("{}…", &value[..*end]), size, font) <= width;
        match ends.partition_point(fits) {
            0 => "…".into(),
            kept => format!("{}…", &value[..ends[kept - 1]]),
        }
    }
}
