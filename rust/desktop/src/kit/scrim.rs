use super::Kit;
use chat_theme::{Rgb, Theme};
use iced::Color;

impl Kit {
    pub(crate) fn scrim(self, progress: f32) -> Color {
        let mut color = scrim(self.skin, self.skin.opacity.scrim);
        color.a *= progress;
        color
    }

    pub(crate) fn hint_background(self) -> Color {
        scrim(self.skin, 0.68)
    }
}

fn scrim(theme: &Theme, alpha: f32) -> Color {
    let c = &theme.colors;
    let opacity = (alpha * 255.).round() as u16;
    let source = c.scrim.channels();
    // Qt 将预乘色和背景分别除以 255 后四舍五入。tiny-skia 的 8 位路径向上取整除以 256。
    let qt = |bg: u8, i: usize| {
        (u16::from(source[i]) * opacity + 127) / 255 + (u16::from(bg) * (255 - opacity) + 127) / 255
    };
    let skia = |bg: u8, alpha: u16| (u16::from(bg) * (255 - alpha)).div_ceil(256);
    // 先匹配聊天画布，再在不透明度相差最多 4 级时选出其余表面误差最小的预乘色。
    let candidate = |alpha| {
        let canvas = c.canvas.channels();
        let rgb: [u16; 3] = std::array::from_fn(|i| {
            qt(canvas[i], i)
                .saturating_sub(skia(canvas[i], alpha))
                .min(alpha)
        });
        let error = |bg: Rgb| {
            let channels = bg.channels();
            (0..3)
                .map(|i| qt(channels[i], i).abs_diff(rgb[i] + skia(channels[i], alpha)))
                .sum::<u16>()
        };
        let total = [c.panel, c.surface, c.bubble_in, c.bubble_out]
            .into_iter()
            .chain(c.channel_backgrounds())
            .map(error)
            .sum::<u16>();
        ((error(c.canvas), total, alpha != opacity), alpha, rgb)
    };
    let (_, a, rgb) = (opacity.saturating_sub(4)..=(opacity + 4).min(255))
        .map(candidate)
        .min_by_key(|&(score, ..)| score)
        .unwrap();
    let [r, g, b] = rgb.map(|v| f32::from(v) / f32::from(a.max(1)));
    Color::from_rgba(r, g, b, f32::from(a) / 255.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_scrim_matches_qt_canvas_and_panel() {
        for mode in chat_theme::Preference::ALL {
            let theme = mode.theme(false);
            let c = &theme.colors;
            for (base, opacity) in [
                (c.canvas, 0.68),
                (c.canvas, theme.opacity.scrim),
                (c.panel, theme.opacity.scrim),
                (c.surface, theme.opacity.scrim),
            ] {
                let color = scrim(theme, opacity);
                let alpha = (opacity * 255.).round() as u16;
                let mut paint = tiny_skia::Paint::default();
                paint.set_color(
                    tiny_skia::Color::from_rgba(color.r, color.g, color.b, color.a).unwrap(),
                );
                let [r, g, b] = base.channels();
                let mut pixmap = tiny_skia::Pixmap::new(16, 1).unwrap();
                pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
                pixmap.fill_rect(
                    tiny_skia::Rect::from_xywh(0., 0., 16., 1.).unwrap(),
                    &paint,
                    tiny_skia::Transform::identity(),
                    None,
                );
                let expected: [u8; 3] = std::array::from_fn(|i| {
                    let src = u16::from(c.scrim.channels()[i]);
                    let bg = u16::from(base.channels()[i]);
                    ((src * alpha + 127) / 255 + (bg * (255 - alpha) + 127) / 255) as u8
                });
                assert_eq!(
                    &pixmap.data()[..3],
                    &expected,
                    "{mode:?} {base:?} {opacity}"
                );
            }
        }
    }
}
