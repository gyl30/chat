use super::{Appearance, Chat, ChatWindow, SelectionBox, TextHit};
use i_slint_core::{
    graphics::FontRequest,
    textlayout::sharedparley::{
        parley::{self, StyleProperty as Property, style::*},
        text_line_height,
    },
    window::WindowInner,
};
use slint::ComponentHandle;
use std::{borrow::Cow, cell::RefCell, ops::Range, rc::Rc};

pub(super) fn styled(message: &chat_ui_core::Message) -> Option<slint::StyledText> {
    if message
        .rich
        .runs
        .iter()
        .all(|r| r.style == Default::default())
    {
        return None;
    }
    let mut source = String::new();
    for run in &message.rich.runs {
        let style = run.style;
        for (index, line) in run.text.split('\n').enumerate() {
            if index != 0 {
                source.push('\n');
            }
            if line.is_empty() {
                continue;
            }
            if style.code && !line.contains('`') && style.link.is_none() {
                source.push_str(&format!("`{line}`"));
                continue;
            }
            let mut part = String::new();
            for c in line.chars() {
                if c.is_ascii_punctuation() || c == ' ' {
                    part.push_str(&format!("&#{};", c as u32));
                } else {
                    part.push(c);
                }
            }
            if let Some(index) = style.link {
                part = format!("[{part}]({index})");
            } else {
                if style.bold {
                    part = format!("**{part}**");
                }
                if style.italic {
                    part = format!("*{part}*");
                }
                if style.strike {
                    part = format!("~~{part}~~");
                }
            }
            source.push_str(&part);
        }
    }
    slint::StyledText::from_markdown(&source).ok()
}

struct Paragraph {
    offset: usize,
    top: f32,
    layout: parley::Layout<()>,
}

struct BodyLayout {
    key: slint::SharedString,
    width: f32,
    height: f32,
    scale: f32,
    lines: Vec<Paragraph>,
    links: Vec<(Range<usize>, usize)>,
}

impl BodyLayout {
    fn shape(
        ui: &ChatWindow,
        chat: &Chat,
        key: slint::SharedString,
        width: f32,
        height: f32,
    ) -> Option<Self> {
        let id = key.parse::<i64>().ok()?;
        let msg = chat.state().messages.iter().find(|msg| msg.id == id)?;
        let skin = ui.global::<Appearance>().get_skin();
        let window = ui.window();
        let scale = window.scale_factor();
        let mut fonts = WindowInner::from_pub(window)
            .try_context()?
            .font_context()
            .borrow_mut();
        let request = FontRequest {
            family: Some(skin.family.clone()),
            pixel_size: Some(i_slint_core::lengths::LogicalLength::new(skin.body)),
            ..Default::default()
        };
        let line_height = text_line_height(&mut fonts, &request).map(|h| h.get() / skin.body);
        let families = [
            FontFamilyName::named(&skin.family),
            FontFamilyName::Generic(GenericFamily::SansSerif),
            FontFamilyName::Generic(GenericFamily::SystemUi),
        ];
        let mut context = parley::LayoutContext::<()>::new();
        let mut top = 0.;
        let mut offset = 0;
        let mut lines = Vec::new();
        let mut links = Vec::new();
        let mut runs = msg
            .rich
            .runs
            .iter()
            .scan(0, |offset, run| {
                let start = *offset;
                *offset += run.text.len();
                Some((start..*offset, run))
            })
            .peekable();
        for line in msg.body.split('\n') {
            let mut builder = context.ranged_builder(&mut fonts, line, scale, false);
            builder.push_default(Property::FontFamily(FontFamily::List(Cow::Borrowed(
                &families,
            ))));
            builder.push_default(Property::FontSize(skin.body));
            builder.push_default(Property::OverflowWrap(OverflowWrap::Anywhere));
            if let Some(ratio) = line_height {
                builder.push_default(Property::LineHeight(LineHeight::FontSizeRelative(ratio)));
            }
            while let Some((range, run)) = runs.peek() {
                if range.start >= offset + line.len() {
                    break;
                }
                let span = range.start.saturating_sub(offset)
                    ..range.end.saturating_sub(offset).min(line.len());
                if !span.is_empty() {
                    let style = run.style;
                    if let Some(index) = style.link {
                        links.push((offset + span.start..offset + span.end, index));
                    } else if style.code && !line[span.clone()].contains('`') {
                        builder.push(
                            Property::FontFamily(FontFamily::Single(FontFamilyName::Generic(
                                GenericFamily::Monospace,
                            ))),
                            span.clone(),
                        );
                        builder.push(Property::FontSize(skin.body * 0.85), span);
                    } else {
                        if style.bold {
                            builder.push(Property::FontWeight(FontWeight::BOLD), span.clone());
                        }
                        if style.italic {
                            builder.push(Property::FontStyle(FontStyle::Italic), span);
                        }
                    }
                }
                if range.end > offset + line.len() {
                    break;
                }
                runs.next();
            }
            let mut layout = builder.build(line);
            layout.break_all_lines(Some(width * scale));
            layout.align(parley::Alignment::Left, Default::default());
            let h = layout.height();
            lines.push(Paragraph {
                offset,
                top,
                layout,
            });
            top += h;
            offset += line.len() + 1;
        }
        for p in &mut lines {
            p.top += (height * scale - top) / 2.;
        }
        Some(Self {
            key,
            width,
            height,
            scale,
            lines,
            links,
        })
    }
    fn hit(&self, x: f32, y: f32) -> TextHit {
        let x = x * self.scale;
        let y = y * self.scale;
        let p = self
            .lines
            .iter()
            .rev()
            .find(|p| p.top <= y)
            .unwrap_or(&self.lines[0]);
        let y = y - p.top;
        let offset = p.offset + parley::Cursor::from_point(&p.layout, x, y).index();
        let link = parley::Cluster::from_point_exact(&p.layout, x, y)
            .and_then(|(cluster, _)| {
                let index = p.offset + cluster.text_range().start;
                self.links.iter().find(|(range, _)| range.contains(&index))
            })
            .map(|(_, link)| link.to_string().into())
            .unwrap_or_default();
        TextHit {
            offset: offset as i32,
            link,
        }
    }
    fn boxes(&self, a: i32, b: i32) -> slint::ModelRc<SelectionBox> {
        let mut boxes = Vec::new();
        for p in &self.lines {
            let cursor = |i: i32| {
                parley::Cursor::from_byte_index(
                    &p.layout,
                    (i as usize).saturating_sub(p.offset),
                    Default::default(),
                )
            };
            parley::Selection::new(cursor(a), cursor(b)).geometry_with(&p.layout, |rect, _| {
                boxes.push(SelectionBox {
                    left: rect.x0 as f32 / self.scale,
                    top: (p.top + rect.y0 as f32) / self.scale,
                    w: (rect.x1 - rect.x0) as f32 / self.scale,
                    h: (rect.y1 - rect.y0) as f32 / self.scale,
                });
            });
        }
        slint::ModelRc::new(slint::VecModel::from(boxes))
    }
}

pub(super) fn bind_selection(ui: &ChatWindow, chat: Rc<RefCell<Chat>>) {
    let cache = RefCell::new(None::<Rc<BodyLayout>>);
    let weak = ui.as_weak();
    let layout = Rc::new(move |key: slint::SharedString, w, h, start: bool| {
        let mut cache = cache.borrow_mut();
        if start
            || !cache
                .as_ref()
                .is_some_and(|c| c.key == key && c.width == w && c.height == h)
        {
            *cache = Some(Rc::new(BodyLayout::shape(
                &weak.upgrade()?,
                &*chat.try_borrow().ok()?,
                key,
                w,
                h,
            )?));
        }
        cache.clone()
    });
    let gesture = layout.clone();
    ui.global::<Appearance>()
        .on_text_hit(move |key, w, h, x, y, start| {
            gesture(key, w, h, start)
                .map(|body| body.hit(x, y))
                .unwrap_or_default()
        });
    ui.global::<Appearance>()
        .on_selection_boxes(move |key, w, h, a, b| {
            layout(key, w, h, false)
                .map(|body| body.boxes(a, b))
                .unwrap_or_default()
        });
}
