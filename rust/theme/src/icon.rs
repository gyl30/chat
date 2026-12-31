use super::Rgb;
use resvg::{tiny_skia as sk, usvg};

/// 把图标画成正方形的 RGBA 像素。给出颜色时整个图标使用这一种颜色。
pub fn icon_pixels(svg: &[u8], side: u32, color: Option<Rgb>) -> Vec<u8> {
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).expect("内置图标");
    let scale = side as f32 / tree.size().width();
    let mut pixels = sk::Pixmap::new(side, side).expect("图标尺寸");
    let scale = sk::Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut pixels.as_mut());
    pixels
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let plain = pixel.demultiply();
            let [r, g, b] = color.map_or([plain.red(), plain.green(), plain.blue()], Rgb::channels);
            [r, g, b, plain.alpha()]
        })
        .collect()
}
