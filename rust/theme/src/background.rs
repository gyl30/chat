use crate::{Rgb, Theme};
use base64::{Engine, engine::general_purpose::STANDARD};
use resvg::{tiny_skia as sk, usvg};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Background {
    #[default]
    Solid,
    Jade,
    Sky,
    Sand,
    Night,
}

impl Background {
    pub const ALL: [Self; 5] = [Self::Solid, Self::Jade, Self::Sky, Self::Sand, Self::Night];

    pub fn name(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Jade => "jade",
            Self::Sky => "sky",
            Self::Sand => "sand",
            Self::Night => "night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "纯色",
            Self::Jade => "青绿",
            Self::Sky => "晴空",
            Self::Sand => "暖沙",
            Self::Night => "夜幕",
        }
    }

    pub fn gradient(self, theme: &Theme) -> [Rgb; 2] {
        let c = &theme.colors;
        match self {
            Self::Solid => [c.canvas; 2],
            Self::Jade => [c.background_jade_start, c.background_jade_end],
            Self::Sky => [c.background_sky_start, c.background_sky_end],
            Self::Sand => [c.background_sand_start, c.background_sand_end],
            Self::Night => [c.background_night_start, c.background_night_end],
        }
    }
}

impl std::fmt::Display for Background {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

fn tile() -> &'static sk::Pixmap {
    static TILE: OnceLock<sk::Pixmap> = OnceLock::new();
    TILE.get_or_init(|| {
        let svg = include_bytes!("../../../qt/resources/chat-background/linework.svg");
        let tree = usvg::Tree::from_data(svg, &usvg::Options::default()).expect("聊天背景图案");
        let mut tile =
            sk::Pixmap::new(tree.size().width() as u32, tree.size().height() as u32).unwrap();
        resvg::render(&tree, sk::Transform::identity(), &mut tile.as_mut());
        tile
    })
}

fn pattern(theme: &Theme) -> sk::Shader<'static> {
    let scale = f32::from(theme.metrics.chat.pattern_tile) / tile().width() as f32;
    sk::Pattern::new(
        tile().as_ref(),
        sk::SpreadMode::Repeat,
        sk::FilterQuality::Bilinear,
        theme.pattern_opacity,
        sk::Transform::from_scale(scale, scale),
    )
}

fn fill(pixels: &mut sk::Pixmap, shader: sk::Shader<'_>) {
    let rect = sk::Rect::from_xywh(0., 0., pixels.width() as f32, pixels.height() as f32).unwrap();
    let paint = sk::Paint {
        shader,
        ..Default::default()
    };
    pixels.fill_rect(rect, &paint, sk::Transform::identity(), None);
}

fn pattern_tile(theme: &Theme) -> sk::Pixmap {
    let size = u32::from(theme.metrics.chat.pattern_tile);
    let mut pixels = sk::Pixmap::new(size, size).unwrap();
    fill(&mut pixels, pattern(theme));
    pixels
}

pub(super) fn pattern_uri(theme: &Theme) -> String {
    format!(
        "data:image/png;base64,{}",
        STANDARD.encode(pattern_tile(theme).encode_png().unwrap())
    )
}

pub struct Wallpaper<T>(RefCell<Option<(&'static Theme, T)>>);

impl<T> Default for Wallpaper<T> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

pub struct Pattern<T> {
    pub image: T,
    pub size: f32,
    pub gradient: [Rgb; 2],
}

impl<T> Pattern<T> {
    pub fn origins(&self, width: f32, height: f32) -> impl Iterator<Item = (f32, f32)> {
        let step = self.size;
        let cols = (width / step).ceil() as usize;
        let rows = (height / step).ceil() as usize;
        (0..rows).flat_map(move |y| (0..cols).map(move |x| (x as f32 * step, y as f32 * step)))
    }
}

impl<T: Clone> Wallpaper<T> {
    pub fn pattern(
        &self,
        choice: Background,
        theme: &'static Theme,
        create: impl FnOnce(u32, u32, Vec<u8>) -> T,
    ) -> Option<Pattern<T>> {
        if choice == Background::Solid {
            return None;
        }
        let mut cache = self.0.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|(last, _)| !std::ptr::eq(*last, theme))
        {
            // tiny-skia 使用预乘透明度，窗口框架接收普通 RGBA。
            let tile = pattern_tile(theme);
            let pixels = tile
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                })
                .collect();
            *cache = Some((theme, create(tile.width(), tile.height(), pixels)));
        }
        Some(Pattern {
            image: cache.as_ref()?.1.clone(),
            size: f32::from(theme.metrics.chat.pattern_tile),
            gradient: choice.gradient(theme),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Preference;

    #[test]
    fn wallpapers_use_qt_palette_and_reuse_current_texture() {
        let cache = Wallpaper::default();
        for mode in Preference::ALL {
            let theme = mode.theme(false);
            let tile = u32::from(theme.metrics.chat.pattern_tile);
            for choice in Background::ALL {
                assert_eq!(serde_json::to_value(choice).unwrap(), choice.name());
                let result = cache.pattern(choice, theme, |w, h, pixels| {
                    assert_eq!((w, h), (tile, tile));
                    assert_eq!(pixels.len(), (w * h * 4) as usize);
                    assert!(pixels.chunks_exact(4).any(|p| p[3] > 0));
                    assert!(pixels.chunks_exact(4).any(|p| p[3] == 0));
                });
                assert_eq!(result.is_some(), choice != Background::Solid);
                if let Some(layout) = result {
                    assert_eq!(layout.gradient, choice.gradient(theme));
                    cache.pattern(choice, theme, |_, _, _| panic!("重复生成背景"));
                }
            }
        }
    }

    #[test]
    fn resizing_only_changes_the_number_of_visible_tiles() {
        let theme = Preference::Light.theme(false);
        let cache = Wallpaper::default();
        let layout = cache
            .pattern(Background::Jade, theme, |_, _, _| ())
            .unwrap();
        let side = theme.metrics.chat.pattern_tile as f32;
        assert_eq!(layout.origins(side, side).collect::<Vec<_>>(), [(0., 0.)]);
        assert_eq!(
            layout.origins(2.1 * side, 0.5 * side).collect::<Vec<_>>(),
            [(0., 0.), (side, 0.), (2. * side, 0.)]
        );
        let layout = cache
            .pattern(Background::Sky, theme, |_, _, _| {
                panic!("切换渐变时应复用图案")
            })
            .unwrap();
        assert_eq!(
            layout.origins(0.5 * side, 2.1 * side).collect::<Vec<_>>(),
            [(0., 0.), (0., side), (0., 2. * side)]
        );
    }
}
