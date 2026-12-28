use super::*;
use crate::view::heading;
use iced::widget::column;
use iced::{
    Fill,
    widget::{
        container,
        image::{Handle, Viewer},
    },
};
use std::path::Path;

fn decode(path: &Path) -> Result<Handle, String> {
    let image = chat_ui_media::decode_picture(path)?.into_rgba8();
    Ok(Handle::from_rgba(
        image.width(),
        image.height(),
        image.into_raw(),
    ))
}

impl App {
    pub(super) fn load_preview(
        &mut self,
        conversation: i64,
        mid: i64,
        item: Option<i64>,
    ) -> Task<Action> {
        let Some(client) = &self.client else {
            return Task::none();
        };
        let transfer = match client.transfer() {
            Ok(t) => t,
            Err(e) => {
                self.info = e;
                return Task::none();
            }
        };
        self.info = "正在打开图片…".into();
        self.files.start(
            Operation::Preview(mid),
            Task::perform(
                async move {
                    let dir = tempfile::tempdir().map_err(|_| "无法创建预览目录")?;
                    let path = dir.path().join("preview");
                    transfer
                        .download_item(conversation, mid, item, &path, 32 * 1024 * 1024)
                        .await?;
                    tokio::task::spawn_blocking(move || {
                        let _dir = dir;
                        decode(&path)
                    })
                    .await
                    .map_err(|_| "无法加载预览")?
                },
                move |result| FileAction::Previewed(conversation, mid, result),
            ),
        )
    }

    pub(crate) fn preview_image(&self) -> Option<Ui<'_>> {
        let handle = self.files.picture.as_ref()?;
        Some(
            container(
                column![
                    row![
                        heading("查看图片"),
                        hint("滚轮缩放，拖动平移"),
                        space::horizontal(),
                        link("关闭", Action::Files(FileAction::ClosePreview))
                    ]
                    .spacing(12)
                    .align_y(Center),
                    Viewer::<Handle>::new(handle.clone())
                        .width(Fill)
                        .height(Fill)
                ]
                .spacing(14),
            )
            .padding(20)
            .width(Fill)
            .height(Fill)
            .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_rejects_arbitrary_files_and_accepts_png_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("preview");
        std::fs::write(&file, b"not a picture").unwrap();
        assert!(decode(&file).is_err());
        ::image::RgbaImage::new(16, 8)
            .save_with_format(&file, ::image::ImageFormat::Png)
            .unwrap();
        assert!(decode(&file).is_ok());
    }
}
