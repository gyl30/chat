use super::scene::{Scene, Shape, Style, area, height, paragraph, tint, width};
use crate::{
    appearance::rgb,
    files::state::{Phase, Playback},
    kit::{Kit, Size},
};
use chat_ui_media::size_text;
use iced::widget::image::Handle;
use iced::{Point, Rectangle, widget::canvas::Path};

const BUTTON: f32 = 42.;
/// 圆形按钮和文字之间的距离。
const GAP: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Symbol {
    Download,
    Pause,
    Resume,
    Cancel,
    Open,
}

pub fn symbol(phase: &Phase, upload: bool) -> Symbol {
    match phase {
        Phase::Idle => Symbol::Download,
        Phase::Checking => Symbol::Cancel,
        Phase::Running { .. } if upload => Symbol::Pause,
        Phase::Running { .. } => Symbol::Cancel,
        Phase::Paused { .. } | Phase::Failed(_) => Symbol::Resume,
        Phase::Done => Symbol::Open,
    }
}

/// 已收到的附件的下载状态，没有下载时为空。
pub fn transfer(phase: &Phase, size: u64) -> String {
    if *phase == Phase::Idle {
        return String::new();
    }
    details(phase, size, false)
}

fn details(phase: &Phase, size: u64, upload: bool) -> String {
    let whole = size_text(size, 1);
    let progress =
        |done: u64, total: u64| format!("{} / {}", size_text(done, 1), size_text(total, 1));
    match phase {
        Phase::Idle => whole,
        Phase::Checking if upload => format!("正在校验文件… · {whole}"),
        Phase::Checking => "正在申请下载…".into(),
        Phase::Running { done, total } => progress(*done, *total),
        Phase::Paused { done: 0, .. } => format!("已暂停 · {whole}"),
        Phase::Paused { done, total } => format!("已暂停 · {}", progress(*done, *total)),
        Phase::Done => "已下载".into(),
        Phase::Failed(_) if upload => format!("已暂停 · {whole}"),
        Phase::Failed(_) => "下载失败".into(),
    }
}

/// 圆形按钮、名称和说明，`mark` 为空时按钮里不画标记。
pub fn row(
    kit: Kit,
    scene: &mut Scene,
    row: Rectangle,
    (name, about): (&str, &str),
    phase: &Phase,
    mark: Option<Symbol>,
) {
    let c = kit.colors();
    let button = area(row.x, row.y + 6., BUTTON, BUTTON);
    let ink = rgb(c.on_accent);
    scene.face(button, BUTTON / 2., rgb(c.accent));
    if let Phase::Running { done, total } | Phase::Paused { done, total } = phase {
        let part = *done as f32 / (*total).max(1) as f32;
        if part > 0. {
            scene.shape(Shape::arc(button.shrink(4.), -90., 360. * part, ink, 2.));
        }
    }
    let Point { x, y } = button.center();
    let mut line = |points: &[(f32, f32)]| {
        let points: Vec<_> = points.iter().map(|(dx, dy)| (x + dx, y + dy)).collect();
        scene.shape(Shape::line(&points, ink, 2.));
    };
    match mark {
        None => {}
        Some(Symbol::Pause) => {
            line(&[(-3., -6.), (-3., 6.)]);
            line(&[(3., -6.), (3., 6.)]);
        }
        Some(Symbol::Resume) => scene.shape(Shape::polygon(
            &[(x - 4., y - 7.), (x + 7., y), (x - 4., y + 7.)],
            ink,
        )),
        Some(Symbol::Download) => {
            line(&[(0., -7.), (0., 5.)]);
            line(&[(-5., 0.), (0., 5.), (5., 0.)]);
        }
        Some(Symbol::Cancel) => {
            line(&[(-5., -5.), (5., 5.)]);
            line(&[(-5., 5.), (5., -5.)]);
        }
        Some(Symbol::Open) => line(&[(-6., 0.), (-2., 4.), (6., -5.)]),
    }
    let left = row.x + BUTTON + GAP;
    let room = row.width - BUTTON - GAP;
    if room <= 0. {
        return;
    }
    let name = Style::semibold(kit, Size::Title).elided_middle(name, room);
    let at = Point::new(left, row.y + 5. + ((24. - height(&name)) / 2.).round());
    scene.paragraph(name, at, rgb(c.text));
    let about = Style::new(kit, Size::Meta).elided(about, room);
    let at = Point::new(left, row.y + 29. + ((19. - height(&about)) / 2.).round());
    scene.paragraph(about, at, rgb(c.text_secondary));
}

pub struct File<'a> {
    pub name: &'a str,
    pub size: u64,
    pub phase: &'a Phase,
    pub upload: bool,
}

impl File<'_> {
    pub fn draw(&self, kit: Kit, scene: &mut Scene, bounds: Rectangle) {
        let mark = symbol(self.phase, self.upload);
        let about = self.details();
        row(
            kit,
            scene,
            bounds,
            (self.name, &about),
            self.phase,
            Some(mark),
        );
    }

    fn details(&self) -> String {
        details(self.phase, self.size, self.upload)
    }

    /// 图片左下角的标签，返回它的位置。
    pub fn chip(&self, kit: Kit, scene: &mut Scene, frame: Rectangle) -> Rectangle {
        let c = kit.colors();
        let glyph = match symbol(self.phase, self.upload) {
            Symbol::Cancel => "✕ ",
            Symbol::Download | Symbol::Resume => "↓ ",
            Symbol::Pause | Symbol::Open => "",
        };
        let label = Style::semibold(kit, Size::Meta).line(&format!("{glyph}{}", self.details()));
        let tall = kit.line(Size::Meta) + 6.;
        let bounds = area(
            frame.x + 8.,
            frame.y + frame.height - 8. - tall,
            width(&label) + 16.,
            tall,
        );
        let fill = tint(c.media_overlay, kit.skin.opacity.media_overlay);
        scene.badge(bounds, fill, label, rgb(c.media_overlay_text));
        bounds
    }
}

pub fn clock(seconds: i64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub fn seconds(duration_ms: i64) -> i64 {
    (duration_ms / 1000).max(1)
}

pub struct Voice<'a> {
    pub duration_ms: i64,
    pub waveform: &'a [u8],
    pub playback: Playback,
    /// 还没有发送成功的语音不能播放。
    pub ready: bool,
}

impl Voice<'_> {
    pub fn width(&self, inner: f32) -> f32 {
        inner.min((190 + 2 * seconds(self.duration_ms).min(60)) as f32)
    }

    pub fn draw(&self, kit: Kit, scene: &mut Scene, row: Rectangle) {
        let c = kit.colors();
        let button = area(
            row.x,
            row.y + ((row.height - BUTTON) / 2.).floor(),
            BUTTON,
            BUTTON,
        );
        let fill = if self.ready {
            c.accent
        } else {
            c.accent_disabled
        };
        let ink = rgb(c.on_accent);
        scene.face(button, BUTTON / 2., rgb(fill));
        let Point { x, y } = button.center();
        let Playback {
            loading,
            playing,
            position,
        } = self.playback;
        if loading {
            scene.shape(Shape::arc(button.shrink(10.), -90., -270., ink, 2.));
        } else if playing {
            for dx in [-4., 4.] {
                scene.shape(Shape::line(&[(x + dx, y - 6.), (x + dx, y + 6.)], ink, 3.));
            }
        } else {
            scene.shape(Shape::polygon(
                &[(x - 4., y - 8.), (x + 8., y), (x - 4., y + 8.)],
                ink,
            ));
        }
        let idle = !loading && !playing && position == 0;
        let style = Style::new(kit, Size::Meta);
        let label = style.line(&if idle {
            clock(seconds(self.duration_ms))
        } else {
            clock(position.max(0) / 1000)
        });
        let label_width = width(&style.line("00:00"));
        let left = row.x + BUTTON + GAP;
        let room = (row.width - BUTTON - GAP - label_width - 8.).max(0.);
        let bars = ((room / 4.) as usize).clamp(1, 48);
        let played = position as f32 / self.duration_ms.max(1) as f32;
        // Qt 的 24 像素波形使用 QRect::center，中心在第 12 个像素。
        let middle = row.center_y().floor() - 1.;
        for bar in 0..bars {
            let sample = self
                .waveform
                .get(bar * self.waveform.len() / bars)
                .copied()
                .unwrap_or_default();
            let tall = f32::from((u16::from(sample) * 24 / 255).max(3));
            let color = if !idle && (bar as f32 + 0.5) / bars as f32 <= played {
                rgb(c.accent)
            } else {
                tint(c.text_secondary, 0.55)
            };
            let at = Point::new(
                left + (bar as f32 * room / bars as f32).floor(),
                middle - tall / 2.,
            );
            let shape = Path::rounded_rectangle(at, iced::Size::new(2.5, tall), 1.25.into());
            scene.shape(Shape::fill(shape, color));
        }
        let right = area(
            row.x + row.width - width(&label),
            row.y,
            width(&label),
            row.height,
        );
        scene.centered(label, right, rgb(c.text_secondary));
    }
}

/// 普通气泡在布局时已限制图片框宽度，频道则可以占用整行。
fn fitted_picture(frame: Rectangle, ratio: f32) -> Rectangle {
    let wide = frame.width.min(frame.height * ratio);
    let tall = wide / ratio;
    area(
        frame.x + ((frame.width - wide) / 2.).round(),
        frame.y + ((frame.height - tall) / 2.).round(),
        wide,
        tall,
    )
}

/// 图片框。加载前后大小相同，历史消息不会跳动。
pub fn picture(
    kit: Kit,
    scene: &mut Scene,
    frame: Rectangle,
    handle: Option<Handle>,
    status: &str,
) {
    let c = kit.colors();
    scene.face(frame, 8., rgb(c.subtle));
    if let Some(handle) = handle {
        let ratio = match handle {
            Handle::Rgba { width, height, .. } if width > 0 && height > 0 => {
                width as f32 / height as f32
            }
            _ => 4. / 3.,
        };
        scene.image(handle, fitted_picture(frame, ratio));
        return;
    }
    let label = paragraph(
        status,
        kit.px(Size::Body),
        kit.line(Size::Body),
        kit.regular_font(),
        Some(frame.width - 24.),
    );
    scene.centered(label, frame, rgb(c.text_secondary));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_channel_pictures_use_the_available_frame() {
        let channel = area(20., 14., 800., 240.);
        let chat = area(0., 0., 320., 240.);
        assert_eq!(fitted_picture(channel, 2.), area(180., 14., 480., 240.));
        assert_eq!(fitted_picture(chat, 2.), area(0., 40., 320., 160.));
        assert_eq!(fitted_picture(channel, 0.5), area(360., 14., 120., 240.));
    }

    #[test]
    fn transfers_describe_their_direction() {
        let running = Phase::Running {
            done: 1024,
            total: 4096,
        };
        assert_eq!(details(&running, 4096, true), "1.0 KiB / 4.0 KiB");
        assert_eq!(symbol(&running, true), Symbol::Pause);
        assert_eq!(symbol(&running, false), Symbol::Cancel);
        assert_eq!(
            details(&Phase::Checking, 1024, true),
            "正在校验文件… · 1.0 KiB"
        );
        assert_eq!(details(&Phase::Checking, 1024, false), "正在申请下载…");
        assert_eq!(
            details(&Phase::Failed("断开".into()), 1024, false),
            "下载失败"
        );
    }
}
