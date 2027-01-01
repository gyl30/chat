//! 一行消息的排版，尺寸规则与 Qt 的 message_delegate 相同。
use super::{
    Hit, Part, Receipt, Row, attachment,
    body::Body,
    poll,
    scene::{Scene, Shape, Style, area, width},
};
use crate::{
    appearance::rgb,
    items,
    kit::{Kit, Size},
    number, string,
};
use chat_ui_media::rich_text;
use iced::{Color, Point, Rectangle, Vector, widget::canvas::Path};

const AVATAR_LETTER: f32 = 13.;
const RING: f32 = 9.;
const GUTTER: f32 = 30.;
const RECEIPT: f32 = 17.;
const POST_PADDING: Vector = Vector::new(20., 14.);

pub struct Built {
    /// 铺在悬停底色下面的底色。
    pub ground: Vec<(Rectangle, Color)>,
    frame: Scene,
    content: Scene,
    content_at: Vector,
    body: Body,
    body_at: Vector,
    hits: Vec<Hit>,
    pub bubble: Rectangle,
    /// 日期和未读标记的高度，悬停底色从它下面开始。
    pub banner: f32,
    pub height: f32,
    failure: Option<String>,
}

impl Built {
    pub fn draw(
        &self,
        renderer: &mut iced::Renderer,
        bounds: Rectangle,
        clip: Rectangle,
        scroll: Option<f32>,
    ) {
        self.frame.draw(renderer, bounds, clip, scroll);
        let content = Rectangle {
            width: self.bubble.width,
            height: self.bubble.height,
            ..bounds + self.content_at
        };
        self.content.draw(renderer, content, clip, scroll);
    }

    pub fn body(&self) -> &Body {
        &self.body
    }

    /// 正文左上角在这一行中的位置。
    pub fn body_origin(&self) -> Vector {
        self.body_at
    }

    pub fn part(&self, point: Point) -> (Part, Option<String>) {
        if let Some(hit) = self.hits.iter().find(|hit| hit.area.contains(point)) {
            return (hit.part.clone(), hit.tip.clone().or(self.failed_at(point)));
        }
        let local = point - self.body_at;
        if let Some(code) = self.body.copy(local) {
            return (Part::CopyCode(code.into()), self.failed_at(point));
        }
        if let Some(url) = self.body.link(local) {
            let tip = chat_ui_media::rich_text::task_command(url)
                .map_or_else(|| url.into(), |command| format!("回复 {command}"));
            return (Part::Link(url.into()), self.failed_at(point).or(Some(tip)));
        }
        let part = match self.body.code(local) {
            Some(code) => Part::Code(code.into()),
            None if self.bubble.contains(point) => Part::Body,
            None => Part::Background,
        };
        (part, self.failed_at(point))
    }

    /// 日期、未读标记和时间条不响应指针。
    pub fn separated(&self, point: Point) -> bool {
        point.y < self.banner
    }

    fn failed_at(&self, point: Point) -> Option<String> {
        self.failure.clone().filter(|_| self.bubble.contains(point))
    }

    /// 某个可点按部分的位置。
    pub fn area(&self, part: &Part) -> Option<Rectangle> {
        self.hits
            .iter()
            .find(|hit| hit.part == *part)
            .map(|hit| hit.area)
    }
}

/// 气泡最大宽度。选择消息时左侧让出圆圈的位置。
fn widest(kit: Kit, width: f32, gutter: f32) -> f32 {
    let sizes = &kit.metrics().message;
    let reserved = f32::from(sizes.side_margin * 2 + sizes.avatar_skip);
    (width.max(320.) - reserved - gutter)
        .min(f32::from(sizes.max_width))
        .max(180.)
}

/// 时间接在正文末行之后，放不下时另起一行。返回时间的顶部。
fn place_time(
    end: Option<(f32, f32)>,
    text_height: f32,
    needed: f32,
    inner: f32,
    line: f32,
) -> (f32, f32) {
    match end {
        Some((right, bottom)) if right + needed <= inner => {
            ((bottom - line).max(0.), right + needed)
        }
        _ => (text_height + 2., 0.),
    }
}

struct Content {
    scene: Scene,
    body: Body,
    body_top: f32,
    hits: Vec<Hit>,
    width: f32,
    height: f32,
}

impl Row<'_> {
    pub fn build(&self, kit: Kit, width: f32) -> Built {
        let c = kit.colors();
        let sizes = &kit.metrics().message;
        let gutter = if self.choice.is_some() { GUTTER } else { 0. };
        let (padding, limit) = if self.channel.is_some() {
            (POST_PADDING, (width - gutter).max(1.))
        } else {
            let padding = Vector::new(
                f32::from(sizes.padding_horizontal),
                f32::from(sizes.padding_vertical),
            );
            (padding, widest(kit, width, gutter))
        };
        let content = self.content(kit, (limit - 2. * padding.x).max(80.));
        let deleted = self.message["deleted"] == true;
        let avatar_side = f32::from(sizes.avatar);
        let show_avatar = self.ends && !deleted;
        let mut frame = Scene::default();
        let mut top = 0.;
        if let Some(day) = &self.day {
            let style = Style::semibold(kit, Size::Meta);
            let label = style.line(day);
            let tall = f32::from(sizes.date_height);
            let wide = super::scene::width(&label) + 20.;
            top += f32::from(sizes.date_margin_top);
            let pill = area(((width - wide) / 2.).floor(), top, wide, tall);
            frame.face(pill, tall / 2., rgb(c.day_pill));
            frame.centered(label, pill, rgb(c.text_secondary));
            top += tall + f32::from(sizes.date_margin_bottom);
        }
        if self.unread {
            let band = area(0., top, width, f32::from(sizes.date_height));
            frame.face(band, 0., rgb(c.day_pill));
            let label = Style::semibold(kit, Size::Meta).line("未读消息");
            frame.centered(label, band, rgb(c.text_secondary));
            top += band.height;
        }
        if self.channel.is_some() {
            let style = Style::semibold(kit, Size::Meta);
            let band = area(0., top, width, style.height() + 16.);
            frame.face(band, 0., rgb(c.canvas));
            let clock = crate::view::date(&self.message["timestamp"], "%H:%M");
            frame.centered(style.line(&clock), band, rgb(c.text_secondary));
            top += band.height;
        }
        let banner = top;
        let wide = if self.channel.is_some() {
            limit
        } else {
            top += f32::from(if self.starts {
                sizes.margin_top
            } else {
                sizes.margin_top_attached
            });
            limit.min(content.width + 2. * padding.x)
        };
        let mut tall = content.height + 2. * padding.y;
        if show_avatar {
            tall = tall.max(avatar_side);
        }
        let side = f32::from(sizes.side_margin);
        let margin = side + f32::from(sizes.avatar_skip);
        let left = if self.channel.is_some() {
            gutter
        } else if self.outgoing {
            width - margin - wide
        } else {
            margin + gutter
        };
        let bubble = area(left, top, wide, tall);
        let height = top + tall + f32::from(sizes.margin_bottom);
        let mut hits = Vec::new();
        if let Some(chosen) = self.choice
            && self.selectable
        {
            let row = area(0., banner, width, height - banner);
            let center = Point::new(side + RING, bubble.center_y().min(bubble.y + 21.));
            choice(kit, &mut frame, row, center, chosen);
        }
        if show_avatar {
            let x = if self.outgoing {
                width - side - avatar_side
            } else {
                side + gutter
            };
            let area = area(
                x,
                bubble.y + bubble.height - avatar_side,
                avatar_side,
                avatar_side,
            );
            frame.avatar(kit, area, &self.name, self.avatar.clone(), AVATAR_LETTER);
            hits.push(Hit {
                area,
                part: Part::Avatar,
                tip: Some(self.name.clone()),
            });
        }
        let mut ground = Vec::new();
        if let Some(position) = self.channel {
            ground.push((area(0., 0., width, banner), rgb(c.surface)));
            let tint = rgb(c.channel_background(position));
            ground.push((area(0., banner, width, height - banner), tint));
            if self.outlined && self.choice.is_none() {
                let path = Path::rectangle(
                    Point::new(bubble.x + 1., bubble.y + 1.),
                    iced::Size::new(bubble.width - 2., bubble.height - 2.),
                );
                frame.shape(Shape::stroke(path, rgb(c.message_focus), 1.5));
            }
        } else {
            self.backdrop(kit, &mut frame, bubble);
        }
        let content_at = Vector::new(bubble.x, bubble.y) + padding;
        let inner = content.hits.into_iter().map(|hit| Hit {
            area: hit.area + content_at,
            ..hit
        });
        Built {
            ground,
            frame,
            content: content.scene,
            content_at,
            body: content.body,
            body_at: content_at + Vector::new(0., content.body_top),
            hits: inner.chain(hits).collect(),
            bubble,
            banner,
            height,
            failure: match &self.receipt {
                Some(Receipt::Failed(reason)) if reason.is_empty() => Some("发送失败".into()),
                Some(Receipt::Failed(reason)) => Some(reason.clone()),
                _ => None,
            },
        }
    }

    fn backdrop(&self, kit: Kit, frame: &mut Scene, bubble: Rectangle) {
        let c = kit.colors();
        let sizes = &kit.metrics().message;
        let fill = rgb(if self.outgoing {
            c.bubble_out
        } else {
            c.bubble_in
        });
        // Qt 的圆角是二次曲线，比同样半径的圆弧更贴近直角。
        let curve = |value: u16| f32::from(value) * 0.86;
        let large = curve(sizes.radius.into());
        let corner = |outer: bool| {
            if outer {
                large
            } else {
                curve(sizes.attached_radius)
            }
        };
        let mut radius = iced::border::radius(large);
        if self.outgoing {
            radius = radius
                .top_right(corner(self.starts))
                .bottom_right(corner(self.ends));
        } else {
            radius = radius
                .top_left(corner(self.starts))
                .bottom_left(corner(self.ends));
        }
        frame.face(bubble, radius, fill);
        if self.ends {
            frame.shape(Shape::fill(tail(kit, bubble, self.outgoing), fill));
        }
        if self.outlined && self.choice.is_none() {
            let path = outline(kit, bubble, self.outgoing, self.starts, self.ends);
            frame.shape(Shape::stroke(path, rgb(c.message_focus), 1.5));
        }
    }

    fn content(&self, kit: Kit, inner: f32) -> Content {
        let c = kit.colors();
        let sizes = &kit.metrics().message;
        let m = &*self.message;
        let deleted = m["deleted"] == true;
        let mut scene = Scene::default();
        let mut hits = Vec::new();
        let mut wide = 0.0_f32;
        let mut top = 0.;
        let link = rgb(c.link);
        if self.sender && self.starts && !deleted {
            let style = Style::semibold(kit, Size::Body);
            let label = style.elided(&self.name, inner);
            wide = wide.max(width(&label));
            scene.paragraph(label, Point::new(0., top), rgb(c.message_sender));
            top += style.height() + f32::from(sizes.name_gap);
        }
        let origin = string(&m["forwarded_from"]);
        if !deleted && (!origin.is_empty() || m["mention_all"] == true) {
            let style = Style::semibold(kit, Size::Meta);
            let label = if origin.is_empty() {
                "@所有人".into()
            } else {
                format!("转发自 {origin}")
            };
            let label = style.elided(&label, inner - 10.);
            wide = wide.max(10. + width(&label));
            scene.paragraph(label, Point::new(9., top + 1.), link);
            scene.face(area(0., top + 1., 3., style.height() - 1.), 0., link);
            top += style.height() + 6.;
        }
        let mut quote = None;
        if !deleted && m["reply"]["id"].is_number() {
            let author = Style::semibold(kit, Size::Body);
            let preview = Style::new(kit, Size::Meta);
            let reply = &m["reply"];
            let name = author.elided(&self.quoted, inner - 10.);
            let text = if reply["deleted"] == true {
                "消息已撤回".into()
            } else {
                simplified(string(&reply["text"]))
            };
            let text = preview.elided(&text, inner - 10.);
            wide = wide.max(10. + width(&name).max(width(&text)));
            let tall = author.height() + preview.height() + 6.;
            scene.face(area(0., top + 1., 3., tall - 6.), 0., link);
            scene.paragraph(name, Point::new(9., top), link);
            scene.paragraph(
                text,
                Point::new(9., top + author.height() + 2.),
                rgb(c.text_secondary),
            );
            quote = Some((top, tall));
            top += tall;
        }
        let file = &m["attachment"];
        let attached = !deleted && file.is_object();
        let transfer = attachment::File {
            name: string(&file["filename"]),
            size: number(&file["size"]).max(0) as u64,
            phase: &self.phase,
            upload: self.receipt_waits(),
        };
        if attached && let Some((picture, status)) = &self.picture {
            let room = if self.channel.is_some() {
                inner
            } else {
                inner.min(320.)
            };
            let frame = area(0., top, room, 240.);
            attachment::picture(kit, &mut scene, frame, picture.clone(), status);
            let chip = transfer.chip(kit, &mut scene, frame);
            hits.push(Hit::new(chip, Part::Transfer));
            hits.push(Hit::new(frame, Part::Picture));
            wide = wide.max(frame.width);
            top += frame.height + 8.;
        }
        let at = Point::new(0., top);
        let row_height = f32::from(kit.metrics().list.file_row_height);
        let mut body = Body::default();
        if attached && let Some((duration_ms, waveform)) = &self.voice {
            let voice = attachment::Voice {
                duration_ms: *duration_ms,
                waveform,
                playback: self.playback,
                ready: !self.receipt_waits(),
            };
            let row = area(0., top, voice.width(inner), row_height);
            voice.draw(kit, &mut scene, row);
            let part = if voice.ready {
                Part::Voice
            } else {
                Part::Transfer
            };
            hits.push(Hit::new(row, part));
            (body.width, body.height) = (row.width, row.height);
        } else if attached && self.picture.is_none() {
            let row = area(0., top, inner.min(330.), row_height);
            transfer.draw(kit, &mut scene, row);
            hits.push(Hit::new(row, Part::Transfer));
            (body.width, body.height) = (row.width, row.height);
        } else if let Some(card) = &self.poll {
            body.width = inner.min(350.);
            let bounds = area(0., top, body.width, 0.);
            let question = string(&m["text"]);
            body.height = poll::poll(
                kit,
                &mut scene,
                &mut hits,
                bounds,
                question,
                card,
                &self.recent,
            );
        } else if !deleted && m["content"] == "bundle" {
            body.width = inner.min(320.);
            let bounds = area(0., top, body.width, 0.);
            body.height = poll::bundle(kit, &mut scene, bounds, string(&m["text"]));
            hits.push(Hit::new(
                area(0., top, body.width, body.height),
                Part::Bundle,
            ));
        } else {
            (scene, body) = self.text(kit, scene, at, inner);
        }
        wide = wide.max(body.width);

        let small = Style::new(kit, Size::Small);
        let time = self.time();
        let clock = small.line(&time);
        let clock_width = width(&clock);
        let receipt = self.receipt.as_ref().filter(|_| !deleted);
        let receipt_width = if receipt.is_some() { RECEIPT } else { 0. };
        let gap = if clock_width > 0. && receipt.is_some() {
            3.
        } else {
            0.
        };
        let meta = clock_width + gap + receipt_width;
        let needed = f32::from(sizes.time_gap) + meta;
        let mut height = top + body.height;
        let mut time_top = 0.;
        if meta > 0. {
            let line = small.height();
            let (place, reach) = place_time(body.end, body.height, needed, inner, line);
            time_top = place;
            wide = wide.max(reach).max(meta);
            height = height.max(top + time_top + line);
        }
        if self.channel.is_some() {
            wide = inner;
        }

        let chip_height = small.height() + 8.;
        let (mut x, mut y) = (0., 6.);
        let mut chips = Vec::new();
        for reaction in items(&m["reactions"]).iter().filter(|_| !deleted) {
            let emoji = string(&reaction["emoji"]);
            let users = items(&reaction["users"]);
            let label = small.line(&format!("{emoji} {}", users.len()));
            let chip = width(&label) + 16.;
            if x > 0. && x + chip > inner {
                x = 0.;
                y += chip_height + 4.;
            }
            let own = users.iter().any(|user| *user == self.user);
            chips.push((area(x, height + y, chip, chip_height), label, own, emoji));
            wide = wide.max(x + chip);
            x += chip + 4.;
        }
        if !chips.is_empty() {
            height += y + chip_height;
        }
        for (index, (chip, label, own, emoji)) in chips.into_iter().enumerate() {
            let fill = if own { c.reaction_own } else { c.selected };
            scene.face(chip, 10., rgb(fill));
            scene.centered(label, chip, rgb(c.reaction_text));
            hits.push(Hit {
                area: chip,
                part: Part::Reaction(emoji.into()),
                tip: self.reacted.get(index).cloned(),
            });
        }
        let wide = wide.min(inner);
        if let Some((y, tall)) = quote {
            let target = number(&m["reply"]["id"]);
            if m["reply"]["deleted"] != true {
                hits.insert(0, Hit::new(area(0., y, wide, tall), Part::Quote(target)));
            }
        }
        let x = wide - meta;
        scene.paragraph(clock, Point::new(x, top + time_top), rgb(c.message_muted));
        if let Some(receipt) = receipt {
            let area = area(
                x + clock_width + gap,
                top + time_top,
                RECEIPT,
                small.height(),
            );
            mark(kit, &mut scene, area, receipt);
        }
        Content {
            scene,
            body,
            body_top: top,
            hits,
            width: wide,
            height,
        }
    }

    fn text(&self, kit: Kit, scene: Scene, at: Point, inner: f32) -> (Scene, Body) {
        let m = &*self.message;
        let deleted = m["deleted"] == true;
        let names: Vec<&str> = items(&m["mentions"])
            .iter()
            .map(|mention| string(&mention["username"]))
            .collect();
        if m["markdown"] == true && !deleted {
            let mut blocks = rich_text::markdown(string(&m["text"]));
            for block in &mut blocks {
                rich_text::mark_mentions(&mut block.runs, &names);
            }
            return Body::markdown(kit, scene, at, &blocks, &self.copied, inner, false);
        }
        let mut runs = if deleted {
            rich_text::plain("消息已撤回")
        } else if self.picture.is_some() {
            rich_text::plain(string(&m["caption"]))
        } else if m["content"] == "message" && !self.receipt_waits() {
            rich_text::linked(string(&m["text"]))
        } else {
            rich_text::plain(string(&m["text"]))
        };
        rich_text::mark_mentions(&mut runs, &names);
        Body::plain(kit, scene, at, &runs, inner)
    }

    fn receipt_waits(&self) -> bool {
        matches!(self.receipt, Some(Receipt::Waiting | Receipt::Failed(_)))
    }

    fn time(&self) -> String {
        if self.channel.is_some() {
            return String::new();
        }
        let clock = crate::view::date(&self.message["timestamp"], "%H:%M");
        if number(&self.message["edited_at"]) > 0 && self.message["deleted"] != true {
            format!("已编辑 {clock}")
        } else {
            clock
        }
    }
}

/// 引用只看开头，空白合并成一个空格。
fn simplified(text: &str) -> String {
    let start: String = text.chars().take(512).collect();
    start.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn choice(kit: Kit, frame: &mut Scene, row: Rectangle, center: Point, chosen: bool) {
    let c = kit.colors();
    let ring = Path::circle(center, RING);
    if chosen {
        frame.face(row, 0., rgb(c.selected));
        frame.shape(Shape::fill(ring.clone(), rgb(c.accent)));
    }
    let edge = if chosen { c.accent } else { c.border_strong };
    frame.shape(Shape::stroke(ring, rgb(edge), 1.5));
    if chosen {
        let Point { x, y } = center;
        let tick = [(x - 4., y), (x - 1., y + 3.), (x + 5., y - 4.)];
        frame.shape(Shape::line(&tick, rgb(c.on_accent), 2.));
    }
}

/// 发送状态：一个或两个勾、时钟、失败标记。
fn mark(kit: Kit, scene: &mut Scene, area: Rectangle, receipt: &Receipt) {
    let c = kit.colors();
    let x = area.x;
    let y = area.y + (area.height / 2.).floor();
    let center = Point::new(x + 8., y);
    let mut line = |points: &[(f32, f32)], ink| scene.shape(Shape::line(points, rgb(ink), 1.4));
    match receipt {
        Receipt::Sent | Receipt::Read => {
            let read = matches!(receipt, Receipt::Read);
            let ink = if read { c.read } else { c.message_muted };
            let mut tick = |x: f32| line(&[(x, y), (x + 3., y + 3.), (x + 8., y - 3.)], ink);
            if read {
                tick(x);
            }
            tick(x + 5.);
        }
        Receipt::Waiting => {
            let hands = [(center.x, y - 3.), (center.x, y), (center.x + 2., y + 1.)];
            line(&hands, c.message_muted);
            let ring = Path::circle(center, 5.);
            scene.shape(Shape::stroke(ring, rgb(c.message_muted), 1.4));
        }
        Receipt::Failed(_) => {
            line(&[(center.x, y - 2.), (center.x, y + 1.)], c.danger);
            let ring = Path::circle(center, 5.);
            scene.shape(Shape::stroke(ring, rgb(c.danger), 1.4));
            let dot = Path::circle(Point::new(center.x, y + 3.), 0.7);
            scene.shape(Shape::fill(dot, rgb(c.danger)));
        }
    }
}

type Pair = (f32, f32);

/// 尾巴上缘的曲线，坐标相对气泡的下角，向外为正。
fn tail_curve(kit: Kit) -> [Pair; 4] {
    let sizes = &kit.metrics().message;
    [
        (-4., -f32::from(sizes.tail_height)),
        (-1.5, -4.5),
        (0.5, -1.5),
        (f32::from(sizes.tail_width), 0.),
    ]
}

fn mirrored(bubble: Rectangle, outgoing: bool) -> impl Fn(Pair) -> Point {
    let bottom = bubble.y + bubble.height;
    let (base, sign) = if outgoing {
        (bubble.x + bubble.width, 1.)
    } else {
        (bubble.x, -1.)
    };
    move |(x, y)| Point::new(base + sign * x, bottom + y)
}

fn tail(kit: Kit, bubble: Rectangle, outgoing: bool) -> Path {
    let at = mirrored(bubble, outgoing);
    let [start, a, b, tip] = tail_curve(kit);
    Path::new(|path| {
        path.move_to(at(start));
        path.bezier_curve_to(at(a), at(b), at(tip));
        path.bezier_curve_to(at((1.5, 0.3)), at((-1., -0.3)), at((-4., -2.)));
        path.close();
    })
}

fn on_curve([a, b, c, d]: [Pair; 4], t: f32) -> Pair {
    let u = 1. - t;
    let mix = |a: f32, b: f32, c: f32, d: f32| {
        u * u * u * a + 3. * u * u * t * b + 3. * u * t * t * c + t * t * t * d
    };
    (mix(a.0, b.0, c.0, d.0), mix(a.1, b.1, c.1, d.1))
}

/// 气泡连同尾巴的外轮廓。
fn outline(kit: Kit, bubble: Rectangle, outgoing: bool, starts: bool, ends: bool) -> Path {
    let sizes = &kit.metrics().message;
    let large = f32::from(sizes.radius);
    let small = f32::from(sizes.attached_radius);
    let top = -bubble.height;
    let far = -bubble.width;
    let near_top = if starts { large } else { small };
    let near_bottom = if ends { large } else { small };
    let at = mirrored(bubble, outgoing);
    Path::new(|path| {
        path.move_to(at((far + large, top)));
        path.line_to(at((-near_top, top)));
        path.quadratic_curve_to(at((0., top)), at((0., top + near_top)));
        if ends {
            // 尾巴从圆角曲线外侧露出的地方开始。
            let edge = |y: f32| {
                let rise = (-y / near_bottom).clamp(0., 1.).sqrt();
                -near_bottom * (1. - rise) * (1. - rise)
            };
            let curve = tail_curve(kit);
            let points: Vec<Pair> = (0..=20)
                .map(|step| on_curve(curve, step as f32 / 20.))
                .filter(|&(x, y)| x >= edge(y))
                .collect();
            let leave = points.first().map_or(0., |point| point.1);
            for step in 0..=10 {
                let y = -near_bottom + (leave + near_bottom).max(0.) * step as f32 / 10.;
                path.line_to(at((edge(y), y)));
            }
            for point in points {
                path.line_to(at(point));
            }
        } else {
            path.line_to(at((0., -near_bottom)));
            path.quadratic_curve_to(at((0., 0.)), at((-near_bottom, 0.)));
        }
        path.line_to(at((far + large, 0.)));
        path.quadratic_curve_to(at((far, 0.)), at((far, -large)));
        path.line_to(at((far, top + large)));
        path.quadratic_curve_to(at((far, top)), at((far + large, top)));
        path.close();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_follows_the_last_line_when_it_fits() {
        assert_eq!(
            place_time(Some((100., 40.)), 40., 60., 200., 17.),
            (23., 160.)
        );
        assert_eq!(
            place_time(Some((150., 40.)), 43., 60., 200., 17.),
            (45., 0.)
        );
        assert_eq!(place_time(None, 56., 60., 200., 17.), (58., 0.));
    }

    #[test]
    fn bubbles_leave_room_for_avatars_and_selection_circles() {
        let kit = crate::App::default().kit();
        assert_eq!(widest(kit, 1000., 0.), 544.);
        assert_eq!(widest(kit, 500., 0.), 408.);
        assert_eq!(widest(kit, 500., 30.), 378.);
        assert_eq!(widest(kit, 100., 0.), 228.);
    }

    #[test]
    fn channel_posts_span_the_view_and_look_the_same_for_everyone() {
        let message = serde_json::json!({"id":4, "from":1, "timestamp":1736942400000_i64,
            "content":"message", "text":"频道正文", "edited_at":1234});
        let post = |user, position| {
            let app = crate::App {
                user,
                ..Default::default()
            };
            let mut row = app.sent_row(&message, false);
            row.post(position);
            assert!(row.receipt.is_none() && row.time().is_empty());
            row.build(app.kit(), 900.)
        };
        let owner = post(1, 0);
        let subscriber = post(2, 7);
        assert_eq!(owner.bubble, subscriber.bubble);
        assert_eq!(owner.bubble.width, 900.);
        assert_eq!(owner.ground, subscriber.ground);
        assert_ne!(owner.ground, post(2, 1).ground);
        assert!(owner.separated(Point::new(10., owner.banner - 1.)));
    }

    #[test]
    fn quotes_are_collapsed_to_one_line() {
        assert_eq!(simplified(" 甲\n\n 乙\t丙 "), "甲 乙 丙");
    }
}
