use super::{Colors, Preference, Rgb};

const XP: &[(f32, Rgb)] = &[
    (0., Rgb(0x3c8cf6)),
    (0.08, Rgb(0x2d74ea)),
    (0.18, Rgb(0x1462dd)),
    (0.55, Rgb(0x0a5ad8)),
    (0.88, Rgb(0x0853cf)),
    (1., Rgb(0x0640ae)),
];
const AQUA: &[(f32, Rgb)] = &[
    (0., Rgb(0xe9e9e9)),
    (0.5, Rgb(0xd2d2d2)),
    (1., Rgb(0xbdbdbd)),
];

fn gradient(stops: &[(f32, Rgb)], at: f32) -> Rgb {
    let right = stops.partition_point(|(offset, _)| *offset < at);
    let (start, a) = stops[right - 1];
    let (end, b) = stops[right];
    let fraction = (at - start) / (end - start);
    let mut rgb = 0;
    for (from, to) in a.channels().into_iter().zip(b.channels()) {
        let value = from as f32 + (to as f32 - from as f32) * fraction;
        rgb = (rgb << 8) | value.round() as u32;
    }
    Rgb(rgb)
}

pub(super) fn strip(mode: Preference, colors: &Colors, height: u16) -> Vec<Rgb> {
    use Preference::*;
    (0..height)
        .map(|y| {
            if y + 1 == height {
                return match mode {
                    Xp => Rgb(0x0831a8),
                    Aqua => Rgb(0x8f8f8f),
                    Platinum => Rgb(0x555555),
                    _ => colors.border,
                };
            }
            let at = (f32::from(y) + 0.5) / f32::from(height);
            match mode {
                Xp => gradient(XP, at),
                Aqua if y == 0 => Rgb(0xf7f7f7),
                Aqua => gradient(AQUA, at),
                Platinum if y % 2 == 0 => Rgb(0xf4f4f4),
                Platinum => Rgb(0xbdbdbd),
                _ => colors.chat_title_bar,
            }
        })
        .collect()
}
