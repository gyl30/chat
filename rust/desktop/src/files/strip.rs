use super::*;
use crate::kit::{Face, Ui, icon};
use chat_ui_media::clipboard::MAX_PICTURES;
use iced::{
    Center, ContentFit, border,
    widget::{container, image, pin, row, stack},
};

/// 等待随消息发送的一张图片，文件随临时目录一起删除。
#[derive(Clone, Debug)]
pub(crate) struct Picture {
    pub path: PathBuf,
    pub directory: Arc<tempfile::TempDir>,
    /// 发送后在气泡中显示。
    pub preview: Handle,
    /// 输入栏上方显示的正方形部分。
    tile: Handle,
}

impl From<clipboard::Picture> for Picture {
    fn from(picture: clipboard::Picture) -> Self {
        let (width, height) = picture.preview.dimensions();
        let side = width.min(height);
        let (x, y) = ((width - side) / 2, (height - side) / 2);
        let tile = ::image::imageops::crop_imm(&picture.preview, x, y, side, side).to_image();
        Self {
            path: picture.path,
            directory: Arc::new(picture.directory),
            preview: handle(picture.preview),
            tile: handle(tile),
        }
    }
}

/// 各会话等待发送的图片，切换会话后仍然保留。
#[derive(Default)]
pub(crate) struct Strips(HashMap<i64, Vec<Picture>>);

impl Strips {
    fn of(&self, room: i64) -> &[Picture] {
        self.0.get(&room).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn is_empty(&self, room: i64) -> bool {
        self.of(room).is_empty()
    }

    pub fn add(&mut self, room: i64, picture: Picture) -> Result<(), String> {
        let pictures = self.0.entry(room).or_default();
        if pictures.len() >= MAX_PICTURES {
            return Err(format!("一次最多发送 {MAX_PICTURES} 张图片"));
        }
        pictures.push(picture);
        Ok(())
    }

    pub fn remove(&mut self, room: i64, index: usize) {
        if let Some(pictures) = self.0.get_mut(&room)
            && index < pictures.len()
        {
            pictures.remove(index);
        }
    }

    pub fn take(&mut self, room: i64) -> Vec<Picture> {
        self.0.remove(&room).unwrap_or_default()
    }

    pub fn retain(&mut self, rooms: &[Value]) {
        self.0.retain(|id, _| !find(rooms, *id).is_null());
    }
}

impl App {
    /// 输入栏上方等待发送的图片。
    pub(crate) fn picture_strip(&self) -> Option<Ui<'_>> {
        let pictures = self.files.strips.of(self.timeline.id);
        if pictures.is_empty() {
            return None;
        }
        let kit = self.kit();
        let colors = kit.colors();
        let sizes = &kit.metrics().compose;
        let radius = kit.metrics().radius.medium;
        let side = f32::from(sizes.thumbnail);
        let button = f32::from(sizes.remove_button);
        let tiles = pictures.iter().enumerate().map(|(index, picture)| {
            let thumbnail = container(
                image(&picture.tile)
                    .width(side - 2.)
                    .height(side - 2.)
                    .content_fit(ContentFit::Fill)
                    .border_radius(f32::from(radius) - 1.),
            )
            .padding(1)
            .style(move |_| {
                container::Style::default()
                    .border(border::rounded(radius).width(1).color(rgb(colors.border)))
            });
            let remove = kit::press(
                container(kit.glyph(icon!("close"), sizes.remove_icon, rgb(colors.text)))
                    .center_x(button)
                    .center_y(button),
            )
            .on_press(Action::Files(FileAction::Unstage(index)))
            .paint(move |status, focused| {
                let alpha = if status == kit::Status::Idle {
                    0.85
                } else {
                    1.
                };
                Face {
                    background: Some(rgb(colors.surface).scale_alpha(alpha).into()),
                    border: border::rounded(button / 2.)
                        .width(if focused { 1 } else { 0 })
                        .color(rgb(colors.focus)),
                    ..Face::default()
                }
            });
            let remove = kit.tooltip(remove, format!("移除图片 {}", index + 1));
            container(stack![thumbnail, pin(remove).x(side - button - 2.).y(2)])
                .width(side)
                .height(side)
                .into()
        });
        Some(
            row(tiles)
                .spacing(f32::from(sizes.images_spacing))
                .align_y(Center)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Picture {
        clipboard::Picture::stage(::image::RgbaImage::new(64, 32), THUMBNAIL)
            .unwrap()
            .into()
    }

    #[test]
    fn pictures_stay_with_their_room_and_removed_files_disappear() {
        let mut strips = Strips::default();
        for _ in 0..MAX_PICTURES {
            strips.add(1, picture()).unwrap();
        }
        assert!(strips.add(1, picture()).is_err());
        strips.add(2, picture()).unwrap();
        let first = strips.of(1)[0].path.clone();
        let other = strips.of(2)[0].path.clone();
        strips.remove(1, 0);
        assert!(!first.exists());
        assert_eq!(strips.of(1).len(), MAX_PICTURES - 1);
        strips.retain(&[json!({"id":1})]);
        assert!(!other.exists() && strips.is_empty(2));
        let sent = strips.take(1);
        assert!(strips.is_empty(1) && sent[0].path.exists());
    }
}
