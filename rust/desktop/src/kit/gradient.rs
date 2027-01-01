use super::skin::Stops;
use chat_theme::Rgb;
use iced::Color;

fn sample(stops: Stops, position: f32) -> [u8; 3] {
    let next = stops.partition_point(|&(at, _)| at < position);
    let (start, a) = stops[next.saturating_sub(1)];
    let (end, b) = stops[next.min(stops.len() - 1)];
    if end <= start {
        return Rgb(a).channels();
    }
    let amount = (position - start) / (end - start);
    let weight = (amount * 256.).round() as u32;
    let first = Rgb(a).channels();
    let last = Rgb(b).channels();
    std::array::from_fn(|i| {
        if stops.len() == 2 {
            return (f32::from(first[i]) * (1. - amount) + f32::from(last[i]) * amount).round()
                as u8;
        }
        let left = u32::from(first[i]) * 257 * (256 - weight) / 256;
        let right = u32::from(last[i]) * 257 * weight / 256;
        ((left + right + 128) / 257) as u8
    })
}

/// QSS 以边框中线为渐变端点，按像素中心在 1024 色阶表中查色。
pub(super) fn rows(stops: Stops, height: u32, border: u32) -> impl Iterator<Item = (u32, Color)> {
    let span = height.saturating_sub(border).max(1) as f32;
    (border..height.saturating_sub(border)).map(move |y| {
        let t = (y as f32 + 0.5 - border as f32 / 2.) / span;
        let index = (t * 1023.).round();
        let slot = if border == 0 {
            index + 0.5
        } else {
            index - 0.5
        };
        let [r, g, b] = sample(stops, slot / 1024.);
        (y, Color::from_rgb8(r, g, b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_is_excluded_from_the_gradient() {
        let stops: Stops = &[(0., 0xffffff), (1., 0xd4d4d4)];
        let mut fill = rows(stops, 28, 2);
        assert_eq!(fill.next(), Some((2, Color::from_rgb8(253, 253, 253))));
        assert_eq!(fill.last(), Some((25, Color::from_rgb8(215, 215, 215))));
        assert!(rows(stops, 2, 2).next().is_none());
    }

    #[test]
    fn clamps_outer_stops_and_interpolates_each_interval() {
        let stops: Stops = &[(0., 0xffffff), (0.5, 0x000000), (1., 0xff0000)];
        assert_eq!(sample(stops, -0.01), [255; 3]);
        assert_eq!(sample(stops, 0.5), [0, 0, 0]);
        assert_eq!(sample(stops, 0.75), [127, 0, 0]);
        assert_eq!(sample(stops, 1.), [255, 0, 0]);
    }
}
