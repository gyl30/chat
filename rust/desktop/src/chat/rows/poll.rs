//! 消息气泡里的投票卡片和合并记录卡片。
use super::{
    Hit, Part,
    scene::{Scene, Shape, Style, area, height, tint, width},
};
use crate::{
    appearance::rgb,
    kit::{Kit, Size},
    records::card::{Choice, Footer, Mark, PollCard, bundle_card},
    string,
};
use iced::{
    Color, Point, Rectangle,
    widget::{canvas::Path, image::Handle},
};

struct Canvas<'a> {
    kit: Kit,
    scene: &'a mut Scene,
    hits: &'a mut Vec<Hit>,
    origin: Point,
    width: f32,
}

impl Canvas<'_> {
    fn area(&self, x: f32, y: f32, width: f32, height: f32) -> Rectangle {
        area(self.origin.x + x, self.origin.y + y, width, height)
    }

    /// 自动换行的文字，返回高度。
    fn text(&mut self, style: Style, content: &str, x: f32, y: f32, room: f32, ink: Color) -> f32 {
        let paragraph = style.wrapped(content, room);
        let tall = height(&paragraph);
        let at = Point::new(self.origin.x + x, self.origin.y + y);
        self.scene.paragraph(paragraph, at, ink);
        tall
    }

    fn hit(&mut self, area: Rectangle, part: Part, tip: Option<String>) {
        self.hits.push(Hit { area, part, tip });
    }

    fn line(&mut self, center: Point, points: &[(f32, f32)], width: f32) {
        let points: Vec<_> = points
            .iter()
            .map(|(x, y)| (center.x + x, center.y + y))
            .collect();
        let ink = rgb(self.kit.colors().on_accent);
        self.scene.shape(Shape::line(&points, ink, width));
    }

    /// 投票类型、最近投票人的头像和答案解析按钮。
    fn heading(&mut self, card: &PollCard<'_>, faces: &[Option<Handle>], y: f32) -> f32 {
        let kit = self.kit;
        let c = kit.colors();
        let solution = if card.solution.is_some() { 26. } else { 0. };
        let room = self.width - (card.recent.len() as f32 * 15. + 5.) - solution;
        let small = Style::new(kit, Size::Meta);
        let tall = self.text(small, card.kind, 0., y, room, rgb(c.text_secondary));
        let mut x = room.min(width(&small.line(card.kind)) + 8.);
        for (index, person) in card.recent.iter().enumerate() {
            let shown = person["nickname"]
                .as_str()
                .filter(|nickname| !nickname.is_empty())
                .unwrap_or_else(|| string(&person["username"]));
            let bounds = self.area(x, y, 18., 18.);
            let face = faces.get(index).cloned().flatten();
            self.scene.avatar(kit, bounds, shown, face, 10.);
            x += 15.;
        }
        if let Some(explanation) = card.solution {
            let area = self.area(self.width - solution, y - 2., solution, 24.);
            let ring = Path::circle(area.center(), 8.);
            self.scene.shape(Shape::stroke(ring, rgb(c.link), 1.5));
            let mark = Style::semibold(kit, Size::Body).line("?");
            self.scene.centered(mark, area, rgb(c.link));
            self.hit(
                area,
                Part::Solution(explanation.into()),
                Some("查看答案解析".into()),
            );
        }
        tall.max(18.) + 8.
    }

    fn result(&mut self, option: &Choice<'_>, left: f32, y: f32, tall: f32) {
        let kit = self.kit;
        let c = kit.colors();
        let sizes = &kit.metrics().poll;
        let bar_height = f32::from(sizes.bar_height);
        let least = f32::from(sizes.bar_min_width);
        let label = Style::semibold(kit, Size::Body).line(&format!("{}%", option.percent));
        let at = self.area(left - 5. - width(&label), y + 5., 0., 0.);
        self.scene
            .paragraph(label, at.position(), rgb(c.text_secondary));
        let ink = match option.mark {
            Mark::Right => c.online,
            Mark::Wrong => c.danger,
            Mark::Chosen | Mark::None => c.accent,
        };
        let bar_y = y + 5. + tall.max(kit.line(Size::Body)) + f32::from(sizes.bar_gap);
        let room = self.width - left - f32::from(sizes.bar_right);
        let track = self.area(left, bar_y, room, bar_height);
        self.scene.face(track, 2., tint(ink, 0.15));
        let length = least + (room - least) * option.percent as f32 / 100.;
        let bar = self.area(left, bar_y, length, bar_height);
        self.scene.face(bar, 2., rgb(ink));
        if option.mark == Mark::None {
            return;
        }
        let badge = self.area(left - 23., bar_y + bar_height / 2. - 7., 14., 14.);
        self.scene.face(badge, 7., rgb(ink));
        if option.mark == Mark::Wrong {
            self.line(badge.center(), &[(-3., -3.), (3., 3.)], 1.6);
            self.line(badge.center(), &[(-3., 3.), (3., -3.)], 1.6);
        } else {
            self.line(badge.center(), &[(-4., -1.), (-1., 2.), (5., -4.)], 1.6);
        }
    }

    fn choice(&mut self, card: &PollCard<'_>, option: &Choice<'_>, row: Rectangle) {
        let kit = self.kit;
        let c = kit.colors();
        let area = ring_area(kit, row);
        if option.mark == Mark::None {
            let ink = tint(c.text_secondary, 0.7);
            self.scene.shape(ring(area, card.multiple, ink));
        } else if card.pending {
            let arc = Shape::arc(area, -40., -260., rgb(c.accent), 2.);
            self.scene.shape(arc);
        } else {
            let radius = if card.multiple { 3. } else { area.width / 2. };
            self.scene.face(area, radius, rgb(c.accent));
            self.scene.shape(ring(area, card.multiple, rgb(c.accent)));
            self.line(area.center(), &[(-4., 0.), (-1., 3.), (4., -3.)], 1.8);
        }
    }

    fn footer(&mut self, footer: &Footer, y: f32) -> f32 {
        let kit = self.kit;
        let c = kit.colors();
        let small = Style::new(kit, Size::Meta);
        let (label, part) = match footer {
            Footer::Results(label) => (label.as_str(), Some(Part::Results)),
            Footer::Submit(ready) => ("投票", ready.then_some(Part::Vote)),
            Footer::Count(label, false) => {
                let ink = rgb(c.text_secondary);
                return y + self.text(small, label, 0., y + 3., self.width, ink) + 4.;
            }
            Footer::Count(label, true) => {
                let area = self.area(0., y + 6., self.width, small.height());
                self.scene
                    .centered(small.line(label), area, rgb(c.text_secondary));
                return y + small.height() + 16.;
            }
        };
        let tall = kit.line(Size::Body) + 12.;
        let area = self.area(0., y + 4., self.width, tall);
        let ink = if part.is_some() { c.link } else { c.text_muted };
        let label = Style::semibold(kit, Size::Body).line(label);
        self.scene.centered(label, area, rgb(ink));
        if let Some(part) = part {
            self.hit(area, part, None);
        }
        y + tall + 4.
    }
}

/// 画出投票卡片，返回高度。`faces` 是最近投票人的头像。
pub fn poll(
    kit: Kit,
    scene: &mut Scene,
    hits: &mut Vec<Hit>,
    bounds: Rectangle,
    question: &str,
    card: &PollCard<'_>,
    faces: &[Option<Handle>],
) -> f32 {
    let c = kit.colors();
    let width = bounds.width;
    let mut canvas = Canvas {
        kit,
        scene,
        hits,
        origin: bounds.position(),
        width,
    };
    let title = Style::semibold(kit, Size::Body);
    let mut y = canvas.text(title, question, 0., 0., width, rgb(c.text)) + 4.;
    y += canvas.heading(card, faces, y);
    let left = if card.results {
        self::width(&title.line("100%")) + 12.
    } else {
        f32::from(kit.metrics().poll.answer_left)
    };
    for option in &card.options {
        let body = Style::new(kit, Size::Body);
        let tall = canvas.text(body, option.label, left, y + 5., width - left, rgb(c.text));
        let row = canvas.area(0., y, width, tall + if card.results { 18. } else { 20. });
        if card.results {
            canvas.result(option, left, y, tall);
            canvas.hit(row, Part::Body, Some(format!("{} 票", option.votes)));
        } else {
            canvas.choice(card, option, row);
            if !card.pending {
                canvas.hit(row, Part::Option(option.position), None);
            }
        }
        y += row.height;
    }
    canvas.footer(&card.footer, y)
}

fn ring_area(kit: Kit, row: Rectangle) -> Rectangle {
    let side = f32::from(kit.metrics().poll.radio);
    let line = kit.line(Size::Body);
    area(
        row.x + 1.,
        row.y + 5. + (line - side) / 2. + 1.,
        side - 2.,
        side - 2.,
    )
}

/// 选项前的圆圈或方框。
fn ring(area: Rectangle, square: bool, ink: Color) -> Shape {
    let path = if square {
        Path::rounded_rectangle(area.position(), area.size(), 3.0.into())
    } else {
        Path::circle(area.center(), area.width / 2.)
    };
    Shape::stroke(path, ink, 2.)
}

/// 选项被指针指着时圆圈变深。
pub fn hovered_ring(kit: Kit, row: Rectangle, square: bool) -> Shape {
    let ink = rgb(kit.colors().text_secondary);
    ring(ring_area(kit, row), square, ink)
}

/// 合并转发的聊天记录，返回高度。
pub fn bundle(kit: Kit, scene: &mut Scene, bounds: Rectangle, summary: &str) -> f32 {
    let c = kit.colors();
    let card = bundle_card(summary);
    let body = Style::new(kit, Size::Body);
    let title = Style::semibold(kit, Size::Body);
    let secondary = rgb(c.text_secondary);
    let Rectangle { x, y, width, .. } = bounds;
    scene.paragraph(title.line("聊天记录"), Point::new(x, y), rgb(c.text));
    let mut top = title.height() + 6.;
    for line in &card.lines {
        let label = body.elided(line, width);
        scene.paragraph(label, Point::new(x, y + top), secondary);
        top += body.height() + 2.;
    }
    top += 5.;
    scene.face(area(x, y + top, width, 1.), 0., rgb(c.border));
    let count = body.line(&card.count);
    scene.paragraph(count, Point::new(x, y + top + 6.), secondary);
    let open = body.line("查看记录 ›");
    let right = x + width - self::width(&open);
    scene.paragraph(open, Point::new(right, y + top + 6.), rgb(c.link));
    top + body.height() + 10.
}
