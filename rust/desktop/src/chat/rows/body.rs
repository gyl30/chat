//! 可以选择的消息正文：普通文字，或由多个段落组成的 Markdown。
use super::scene::{self, Scene, Shape, area, tint};
use crate::{
    appearance,
    kit::{Kit, Size},
};
use chat_ui_media::rich_text::{Block, Kind, Marker, Run, Runs};
use iced::{
    Color, Font, Point, Rectangle, Renderer, Vector,
    advanced::{
        Renderer as _,
        graphics::text::{Paragraph, cosmic_text::Cursor},
        renderer::Quad,
        text::{
            Alignment, LineHeight, Paragraph as _, Renderer as _, Shaping, Span, Text, Wrapping,
        },
    },
    alignment::Vertical,
    font,
    widget::canvas::Path,
};
use unicode_segmentation::UnicodeSegmentation;

type Spans = Vec<Span<'static, String>>;

const INDENT: f32 = 22.;
const CODE_PADDING: f32 = 7.;
/// 代码块上下的外边距，包括 Qt 文档在代码块前后留下的空段落，因此不与相邻段落的外边距合并。
const CODE_MARGIN: f32 = 5.;
const CODE_LINE: f32 = 1.164;
const EMOJI_LINE: f32 = 1.172;

struct Piece {
    paragraph: Paragraph,
    spans: Spans,
    at: Point,
    color: Color,
}

/// 正文中的一个位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    piece: usize,
    line: usize,
    index: usize,
}

impl Position {
    fn cursor(self) -> Cursor {
        Cursor::new(self.line, self.index)
    }
}

#[derive(Default)]
pub struct Body {
    pieces: Vec<Piece>,
    pub width: f32,
    pub height: f32,
    /// 最后一行的右端和底边，时间可以接在它后面。
    pub end: Option<(f32, f32)>,
    codes: Vec<(Rectangle, String)>,
    copies: Vec<(Rectangle, String)>,
}

struct Frame {
    header: usize,
    left: f32,
    top: f32,
    bottom: f32,
}

fn shape(
    spans: &[Span<'static, String>],
    size: f32,
    line: f32,
    font: Font,
    width: f32,
) -> Paragraph {
    Paragraph::with_spans(Text {
        content: spans,
        bounds: iced::Size::new(width, f32::INFINITY),
        size: size.into(),
        line_height: LineHeight::Absolute(line.into()),
        font,
        align_x: Alignment::Default,
        align_y: Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::WordOrGlyph,
    })
}

fn last_line(paragraph: &Paragraph) -> f32 {
    paragraph
        .buffer()
        .layout_runs()
        .last()
        .map_or(0., |run| run.line_w.ceil())
}

struct Writer {
    kit: Kit,
    scene: Scene,
    origin: Point,
    body: Body,
}

impl Writer {
    fn spans(&self, runs: &[Run], quoted: bool, block: bool) -> Spans {
        let c = self.kit.colors();
        runs.iter()
            .flat_map(|run| {
                let style = run.style;
                let mut font = if style.code {
                    Font::MONOSPACE
                } else if style.bold {
                    appearance::font(self.kit.skin, 700)
                } else {
                    self.kit.regular_font()
                };
                if style.italic {
                    font.style = font::Style::Italic;
                }
                let color = if run.link.is_some() || style.mention {
                    Some(c.link)
                } else if style.code || !quoted {
                    None
                } else {
                    Some(c.text_secondary)
                };
                let mut span = Span::new("")
                    .font(font)
                    .color_maybe(color.map(appearance::rgb))
                    .underline(run.link.is_some())
                    .strikethrough(style.strike);
                span.link.clone_from(&run.link);
                if (style.code && !block)
                    || run
                        .link
                        .as_deref()
                        .is_some_and(|link| link.starts_with("chat-action:"))
                {
                    span = span.background(appearance::rgb(c.subtle));
                }
                scene::with_emoji(&run.text, self.kit.px(Size::Body))
                    .map(move |part| Span {
                        size: part.size,
                        text: part.text,
                        ..span.clone()
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// 写入一段文字，返回它的高度。
    fn write(&mut self, spans: Spans, at: Point, width: f32, size: f32, line: f32) -> f32 {
        let paragraph = shape(&spans, size, line, self.kit.regular_font(), width);
        let height = paragraph.min_height();
        self.body.width = self.body.width.max(at.x + paragraph.min_width().ceil());
        let color = appearance::rgb(self.kit.colors().text);
        self.body.pieces.push(Piece {
            paragraph,
            spans,
            at,
            color,
        });
        height
    }

    fn marker(&mut self, marker: Marker, left: f32, top: f32) {
        let color = appearance::rgb(self.kit.colors().text);
        let line = Kit::wrapped_line(self.kit.px(Size::Body));
        let gap = self
            .kit
            .width(" ", Size::Body, self.kit.regular_font())
            .round();
        let side = (line / 3.).round();
        let at = self.origin + Vector::new(left - gap - side, top + (line - side) / 2.);
        let dot = Rectangle::new(at, iced::Size::new(side, side));
        let circle = Path::circle(dot.center(), side / 2.);
        match marker {
            Marker::Disc => self.scene.shape(Shape::fill(circle, color)),
            Marker::Circle => self.scene.shape(Shape::stroke(circle, color, 1.)),
            Marker::Square => self.scene.face(dot, 0., color),
            Marker::Number(number) => {
                let label =
                    super::scene::Style::new(self.kit, Size::Body).line(&format!("{number}."));
                let x = left - gap - super::scene::width(&label);
                self.scene
                    .paragraph(label, self.origin + Vector::new(x, top), color);
            }
            Marker::Task(done) => {
                let ink = appearance::rgb(self.kit.colors().text_secondary);
                let x = self.origin.x + left - gap - 13.;
                let y = self.origin.y + top + (line - 12.) / 2.;
                let area = Path::rounded_rectangle(
                    Point::new(x, y),
                    iced::Size::new(12., 12.),
                    2.0.into(),
                );
                self.scene.shape(Shape::stroke(area, ink, 1.));
                if done {
                    let tick = [(x + 3., y + 6.), (x + 5.5, y + 8.5), (x + 9.5, y + 3.5)];
                    self.scene.shape(Shape::line(&tick, ink, 1.5));
                }
            }
        }
    }

    fn table(&mut self, rows: &[Vec<Runs>], left: f32, top: f32, width: f32, quoted: bool) -> f32 {
        const SPACING: f32 = 2.;
        let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
        if columns == 0 {
            return 0.;
        }
        let size = self.kit.px(Size::Body);
        let tall = Kit::wrapped_line(size);
        let cells: Vec<Vec<Spans>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|runs| self.spans(runs, quoted, false))
                    .collect()
            })
            .collect();
        let mut widths = vec![4.0_f32; columns];
        for row in &cells {
            for (cell, widest) in row.iter().zip(&mut widths) {
                let natural = shape(cell, size, tall, self.kit.regular_font(), f32::INFINITY);
                *widest = widest.max(natural.min_width().ceil());
            }
        }
        let border = 1. + SPACING;
        let room = width - 2. * border - columns as f32 * (2. + SPACING) + SPACING;
        let natural: f32 = widths.iter().sum();
        if natural > room {
            for value in &mut widths {
                *value = (*value * room / natural).floor().max(8.);
            }
        }
        let line = appearance::rgb(self.kit.colors().border_strong);
        let mut y = top + border;
        let mut right = left;
        for row in cells {
            let mut x = left + border;
            let mut tallest = 0.0_f32;
            for (cell, &wide) in row.into_iter().zip(&widths) {
                tallest =
                    tallest.max(self.write(cell, Point::new(x + 1., y + 5.), wide, size, tall));
                x += wide + 2. + SPACING;
            }
            let mut x = left + border;
            for &wide in &widths {
                let cell = area(x, y, wide + 2., tallest + 9.) + (self.origin - Point::ORIGIN);
                self.scene.outline(cell, line);
                x += wide + 2. + SPACING;
            }
            right = x + 1.;
            y += tallest + 9. + SPACING;
        }
        let bottom = y + 1.;
        let frame = area(left, top, right - left, bottom - top) + (self.origin - Point::ORIGIN);
        self.scene.outline(frame, line);
        self.body.width = self.body.width.max(right);
        bottom - top
    }

    fn blocks(&mut self, blocks: &[Block], copied: &[String], width: f32) {
        let c = self.kit.colors();
        let quote_indent = f32::from(self.kit.metrics().message.quote_indent);
        let size = self.kit.px(Size::Body);
        let tall = Kit::wrapped_line(size);
        let mut y = 0.;
        let mut previous = 0.;
        let mut frames = Vec::new();
        let mut guides: Vec<(u8, f32, f32)> = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let code = matches!(block.kind, Kind::Code { .. });
            let (above, below) = match block.kind {
                Kind::Heading(_) => (8., 4.),
                Kind::Code { .. } => (CODE_MARGIN, CODE_MARGIN),
                _ if block.marker.is_some() => (1., 1.),
                _ => (4., 3.),
            };
            let beside_code =
                code || index > 0 && matches!(blocks[index - 1].kind, Kind::Code { .. });
            if beside_code {
                y += previous + above;
            } else if index > 0 {
                y += f32::max(above, previous);
            }
            let quoted = block.quote > 0;
            let left = f32::from(block.quote) * quote_indent + f32::from(block.indent) * INDENT;
            let room = (width - left).max(20.);
            let top = y;
            if let Some(marker) = block.marker {
                self.marker(marker, left, top);
            }
            self.body.end = None;
            match &block.kind {
                Kind::Text | Kind::Heading(_) => {
                    let scale = match block.kind {
                        Kind::Heading(level) => {
                            [2., 1.5, 1.2, 1., 0.8, 0.7][usize::from(level.clamp(1, 6)) - 1]
                        }
                        _ => 1.,
                    };
                    let spans = self.spans(&block.runs, quoted, false);
                    let size = size * scale;
                    y += self.write(
                        spans,
                        Point::new(left, y),
                        room,
                        size,
                        Kit::wrapped_line(size),
                    );
                    if !quoted && let Some(piece) = self.body.pieces.last() {
                        self.body.end = Some((left + last_line(&piece.paragraph), y));
                    }
                }
                Kind::Code { language } => {
                    let inner = Point::new(left + CODE_PADDING, y + CODE_PADDING);
                    let room = room - 2. * CODE_PADDING;
                    let mut header = Vec::new();
                    if !language.is_empty() {
                        header.push(
                            Span::new(format!("{language}   "))
                                .color(appearance::rgb(c.text_secondary)),
                        );
                    }
                    let fresh = copied.contains(&block.text());
                    let ink = if fresh {
                        Color::TRANSPARENT
                    } else {
                        appearance::rgb(c.link)
                    };
                    header.push(Span::new("复制代码").color(ink).underline(!fresh));
                    let mut below = inner.y + self.write(header, inner, room, size, tall) + 4.;
                    self.body.width += CODE_PADDING;
                    let header = self.body.pieces.len() - 1;
                    let spans = self.spans(&block.runs, false, true);
                    let line = (size * CODE_LINE).ceil();
                    below += self.write(spans, Point::new(inner.x, below), room, size, line);
                    self.body.width = self.body.width.max(
                        inner.x
                            + self.body.pieces[header + 1].paragraph.min_width().ceil()
                            + CODE_PADDING,
                    );
                    y = below + CODE_PADDING;
                    self.body.width = width;
                    let (top, bottom) = (top, y);
                    frames.push((
                        Frame {
                            header,
                            left,
                            top,
                            bottom,
                        },
                        block.text(),
                    ));
                }
                Kind::Rule => {
                    let line = area(left, y + 9., room, 1.) + (self.origin - Point::ORIGIN);
                    self.scene.face(line, 0., tint(c.border_strong, 1.));
                    self.body.width = width;
                    y += tall;
                }
                Kind::Table(rows) => y += self.table(rows, left, y, room, quoted),
            }
            if quoted {
                match guides.last_mut() {
                    Some((depth, _, bottom)) if index > 0 && blocks[index - 1].quote > 0 => {
                        let joined = *bottom;
                        *bottom = if *depth == block.quote { y } else { joined };
                        if *depth != block.quote {
                            guides.push((block.quote, joined, y));
                        }
                    }
                    _ => guides.push((block.quote, top, y)),
                }
            }
            previous = below;
        }
        self.body.height = y;
        if let Some(Block {
            kind: Kind::Code { .. },
            ..
        }) = blocks.last()
        {
            // 时间写在文档末尾的空段落上，略低于文档的底边。
            self.body.height += CODE_MARGIN;
            self.body.end = Some((0., y + 10.));
        }
        self.body.width = self.body.width.min(width);
        let offset = self.origin - Point::ORIGIN;
        for (depth, top, bottom) in guides {
            for level in 0..depth {
                let x = f32::from(level) * quote_indent + 2.;
                self.scene.face(
                    area(x, top, 2., bottom - top) + offset,
                    0.,
                    appearance::rgb(c.border_strong),
                );
            }
        }
        for (frame, code) in frames {
            let bounds = area(
                frame.left,
                frame.top,
                self.body.width - frame.left,
                frame.bottom - frame.top,
            );
            self.scene
                .face(bounds + offset, 0., appearance::rgb(c.subtle));
            let header = &mut self.body.pieces[frame.header];
            let label = header.paragraph.min_width().ceil();
            header.at.x = bounds.x + bounds.width - CODE_PADDING - label;
            let link = header
                .paragraph
                .span_bounds(header.spans.len() - 1)
                .into_iter()
                .next()
                .unwrap_or_default()
                + (header.at - Point::ORIGIN);
            if copied.contains(&code) {
                let done = scene::Style::new(self.kit, Size::Body).line("已复制");
                self.scene
                    .centered(done, link + offset, appearance::rgb(c.online));
            }
            self.body.copies.push((link, code.clone()));
            self.body.codes.push((bounds, code));
        }
    }

    fn finish(mut self) -> (Scene, Body) {
        let offset = self.origin - Point::ORIGIN;
        for piece in &self.body.pieces {
            piece.decorate(&mut self.scene, offset);
        }
        for piece in &self.body.pieces {
            self.scene
                .paragraph(piece.paragraph.clone(), piece.at + offset, piece.color);
        }
        (self.scene, self.body)
    }
}

impl Piece {
    /// 渲染器不画底色、下划线和删除线。
    fn decorate(&self, scene: &mut Scene, offset: Vector) {
        for (index, span) in self.spans.iter().enumerate() {
            if span.highlight.is_none() && !span.underline && !span.strikethrough {
                continue;
            }
            let ink = span.color.unwrap_or(self.color);
            for bounds in self.paragraph.span_bounds(index) {
                let bounds = bounds + (self.at - Point::ORIGIN) + offset;
                if let Some(highlight) = span.highlight
                    && let iced::Background::Color(color) = highlight.background
                {
                    scene.face(bounds, 0., color);
                }
                let mut line = |y: f32| scene.face(area(bounds.x, y, bounds.width, 1.), 0., ink);
                if span.underline {
                    line((bounds.y + bounds.height * 0.88).round());
                }
                if span.strikethrough {
                    line((bounds.y + bounds.height * 0.58).round());
                }
            }
        }
    }

    fn bounds(&self) -> Rectangle {
        Rectangle::new(self.at, self.paragraph.min_bounds())
    }
}

impl Body {
    /// 普通文字。`origin` 是正文在这一行消息中的位置。
    pub fn plain(kit: Kit, scene: Scene, origin: Point, runs: &[Run], width: f32) -> (Scene, Self) {
        let mut writer = Writer {
            kit,
            scene,
            origin,
            body: Self::default(),
        };
        if runs.is_empty() {
            // 没有说明文字的图片仍占一行，时间写在这一行。
            writer.body.height = Kit::wrapped_line(kit.px(Size::Body));
            writer.body.end = Some((0., writer.body.height));
        } else {
            let line = if runs.iter().all(|run| scene::only_emoji(&run.text)) {
                (kit.px(Size::Body) * EMOJI_LINE).ceil()
            } else {
                Kit::wrapped_line(kit.px(Size::Body))
            };
            let spans = writer.spans(runs, false, false);
            let height = writer.write(spans, Point::ORIGIN, width, kit.px(Size::Body), line);
            writer.body.height = height;
            writer.body.end = Some((last_line(&writer.body.pieces[0].paragraph), height));
        }
        writer.finish()
    }

    /// `fill` 表示代码块占满整个宽度，否则与最长的一行一样宽。
    pub fn markdown(
        kit: Kit,
        scene: Scene,
        origin: Point,
        blocks: &[Block],
        copied: &[String],
        width: f32,
        fill: bool,
    ) -> (Scene, Self) {
        let mut writer = Writer {
            kit,
            scene,
            origin,
            body: Self::default(),
        };
        if fill {
            writer.body.width = width;
        }
        writer.blocks(blocks, copied, width);
        writer.finish()
    }

    /// 指针正对着的文字位置。
    pub fn at(&self, point: Point) -> Option<Position> {
        let piece = self
            .pieces
            .iter()
            .position(|piece| piece.bounds().contains(point))?;
        if self.copies.iter().any(|(area, _)| area.contains(point)) {
            return None;
        }
        let local = point - (self.pieces[piece].at - Point::ORIGIN);
        let buffer = self.pieces[piece].paragraph.buffer();
        let on_line = buffer.layout_runs().any(|run| {
            (run.line_top..run.line_top + run.line_height).contains(&local.y)
                && local.x <= run.line_w
        });
        let hit = buffer.hit(local.x, local.y).filter(|_| on_line)?;
        Some(Position {
            piece,
            line: hit.line,
            index: hit.index,
        })
    }

    /// 拖动选择时离指针最近的文字位置。
    pub fn nearest(&self, point: Point) -> Option<Position> {
        let row_last = self
            .pieces
            .partition_point(|piece| piece.at.y <= point.y)
            .saturating_sub(1);
        let top = self.pieces.get(row_last)?.at.y;
        let piece = self.pieces[..row_last]
            .partition_point(|p| p.at.y < top || p.at.x + p.paragraph.bounds().width <= point.x);
        let found = &self.pieces[piece];
        let hit = found
            .paragraph
            .buffer()
            .hit(point.x - found.at.x, (point.y - found.at.y).max(0.))?;
        Some(Position {
            piece,
            line: hit.line,
            index: hit.index,
        })
    }

    pub fn word(&self, at: Position) -> Option<(Position, Position)> {
        let line = self
            .pieces
            .get(at.piece)?
            .paragraph
            .buffer()
            .lines
            .get(at.line)?;
        let text = line.text();
        let (start, word) = text
            .split_word_bound_indices()
            .find(|(start, word)| at.index < start + word.len())
            .or_else(|| text.split_word_bound_indices().next_back())?;
        let end = start + word.len();
        Some((
            Position { index: start, ..at },
            Position { index: end, ..at },
        ))
    }

    pub fn link(&self, point: Point) -> Option<&str> {
        let at = self.at(point)?;
        let piece = &self.pieces[at.piece];
        let span = piece
            .paragraph
            .hit_span(point - (piece.at - Point::ORIGIN))?;
        piece.spans.get(span)?.link.as_deref()
    }

    pub fn code(&self, point: Point) -> Option<&str> {
        found(&self.codes, point)
    }

    pub fn copy(&self, point: Point) -> Option<&str> {
        found(&self.copies, point)
    }

    pub fn text(&self, from: Position, to: Position) -> String {
        let mut lines = Vec::new();
        for (index, piece) in self.pieces.iter().enumerate() {
            if !(from.piece..=to.piece).contains(&index) {
                continue;
            }
            for (number, line) in piece.paragraph.buffer().lines.iter().enumerate() {
                let here = (index, number);
                if here < (from.piece, from.line) || here > (to.piece, to.line) {
                    continue;
                }
                let text = line.text();
                let start = if here == (from.piece, from.line) {
                    from.index
                } else {
                    0
                };
                let end = if here == (to.piece, to.line) {
                    to.index
                } else {
                    text.len()
                };
                lines.push(&text[start..end]);
            }
        }
        lines.join("\n")
    }

    /// 选中的文字换用强调色上的颜色，另排一份备用。
    pub fn recolored(&self, kit: Kit) -> Vec<Paragraph> {
        let on_accent = appearance::rgb(kit.colors().on_accent);
        self.pieces
            .iter()
            .map(|piece| {
                let spans: Spans = piece
                    .spans
                    .iter()
                    .cloned()
                    .map(|span| span.color(on_accent))
                    .collect();
                let bounds = piece.paragraph.bounds();
                shape(
                    &spans,
                    piece.paragraph.size().0,
                    piece.paragraph.buffer().metrics().line_height,
                    kit.regular_font(),
                    bounds.width,
                )
            })
            .collect()
    }

    pub fn draw_selection(
        &self,
        renderer: &mut Renderer,
        origin: Point,
        clip: Rectangle,
        (from, to): (Position, Position),
        recolored: &[Paragraph],
        fill: Color,
    ) {
        for (index, (piece, inverse)) in self.pieces.iter().zip(recolored).enumerate() {
            if !(from.piece..=to.piece).contains(&index) {
                continue;
            }
            let at = piece.at + (origin - Point::ORIGIN);
            let start = if index == from.piece {
                from.cursor()
            } else {
                Cursor::new(0, 0)
            };
            let end = if index == to.piece {
                to.cursor()
            } else {
                Cursor::new(usize::MAX, 0)
            };
            for run in piece.paragraph.buffer().layout_runs() {
                let Some((x, width)) = run.highlight(start, end) else {
                    continue;
                };
                let bounds = area(at.x + x, at.y + run.line_top, width, run.line_height);
                let Some(visible) = bounds.intersection(&clip) else {
                    continue;
                };
                renderer.with_layer(visible, |renderer| {
                    renderer.fill_quad(
                        Quad {
                            bounds,
                            ..Default::default()
                        },
                        fill,
                    );
                    renderer.fill_paragraph(
                        inverse,
                        at - Vector::new(0., scene::lift(inverse)),
                        fill,
                        visible,
                    );
                });
            }
        }
    }
}

fn found(areas: &[(Rectangle, String)], point: Point) -> Option<&str> {
    areas
        .iter()
        .find(|(area, _)| area.contains(point))
        .map(|(_, text)| text.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_in_a_table_stays_in_the_cell_under_the_pointer() {
        let blocks = chat_ui_media::rich_text::markdown(
            "| A | B | C |\n| --- | --- | --- |\n| first | second | third |",
        );
        let (_, body) = Body::markdown(
            crate::App::default().kit(),
            Scene::default(),
            Point::ORIGIN,
            &blocks,
            &[],
            500.,
            false,
        );
        assert_eq!(body.pieces.len(), 6);
        for (cell, text) in body.pieces[3..].iter().zip(["first", "second", "third"]) {
            let bounds = cell.bounds();
            let start = body.at(Point::new(bounds.x, bounds.center_y())).unwrap();
            let end = body
                .nearest(Point::new(bounds.x + bounds.width, bounds.center_y()))
                .unwrap();
            assert_eq!(body.text(start, end), text);
        }
    }

    #[test]
    fn trailing_code_includes_the_separator_only_once() {
        let mut kit = crate::App::default().kit();
        kit.skin = chat_theme::Preference::Light.theme(false);
        let height = |text: &str| {
            let blocks = chat_ui_media::rich_text::markdown(text);
            Body::markdown(
                kit,
                Scene::default(),
                Point::ORIGIN,
                &blocks,
                &[],
                500.,
                false,
            )
            .1
            .height
        };
        assert_eq!(height("```rust\nfn main() {}\n```"), 66.);
        assert_eq!(height("开头\n\n```rust\nlet x = 1;\n```"), 90.);
        assert_eq!(height("```\nhello\n```\n\n结尾"), 91.);
    }
}
