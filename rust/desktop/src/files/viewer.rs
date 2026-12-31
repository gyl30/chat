use super::saving::Attachment;
use super::*;
use crate::kit::{Look, Size, Ui, icon};
use iced::{
    Center, Fill, Length, Point, Rectangle, Vector, border, mouse,
    widget::{canvas, column, container, row, space},
};

/// 预览的下载上限，超过时只能保存原文件。
const LIMIT: u64 = 32 * 1024 * 1024;
const PREVIEW_HEIGHT: f32 = 600.;
const DETAILS_WIDTH: u16 = 480;
const DETAILS_HEIGHT: f32 = 180.;
const LOADING: &str = "正在加载预览…";

enum Content {
    /// 加载完成前先显示消息里的缩略图。
    Loading(Option<Handle>),
    Shown(Handle),
    Failed,
}

/// 图片预览或附件详情。
pub(super) struct Viewer {
    attachment: Attachment,
    content: Content,
    status: String,
    /// 0 表示适应窗口。
    zoom: f32,
    /// 正在选择保存位置，或正在下载的任务。
    choosing: bool,
    saving: Option<u64>,
}

impl Viewer {
    fn handle(&self) -> Option<&Handle> {
        match &self.content {
            Content::Loading(handle) => handle.as_ref(),
            Content::Shown(handle) => Some(handle),
            Content::Failed => None,
        }
    }

    fn loaded(&self) -> bool {
        matches!(self.content, Content::Shown(_))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ViewerAction {
    Loaded(i64, Option<i64>, Result<Handle, String>),
    Zoom(f32),
    Copy,
    Save,
}

fn decode(path: &std::path::Path) -> Result<Handle, String> {
    let reader = ::image::ImageReader::open(path)
        .and_then(|reader| reader.with_guessed_format())
        .map_err(|_| "图片无法预览；可以保存原文件。")?;
    let large = reader
        .into_dimensions()
        .map_or(true, |(w, h)| u64::from(w) * u64::from(h) > 16_000_000);
    if large {
        return Err("图片无法预览，或尺寸过大；可以保存原文件。".into());
    }
    let image =
        chat_ui_media::decode_picture(path).map_err(|_| "图片无法预览；可以保存原文件。")?;
    Ok(handle(image.into_rgba8()))
}

impl App {
    pub(super) fn open_viewer(&mut self, message: i64, item: Option<i64>) -> Task<Action> {
        let Some(attachment) = self.attachment(message, item) else {
            return Task::none();
        };
        let source = attachment.source;
        let picture = attachment.picture;
        let cached = item
            .is_none()
            .then(|| self.media.thumbnail(message).cloned())
            .flatten();
        self.files.viewer = Some(Viewer {
            status: if picture {
                LOADING.into()
            } else {
                attachment.name.clone()
            },
            attachment,
            content: Content::Loading(cached),
            zoom: 0.,
            choosing: false,
            saving: None,
        });
        self.push_dialog(Dialog::Preview);
        if !picture {
            return Task::none();
        }
        let transfer = match self.client.as_ref().map(Client::transfer) {
            Some(Ok(transfer)) => transfer,
            _ => return Task::none(),
        };
        Task::perform(
            async move {
                let directory = tempfile::tempdir().map_err(|_| "无法创建预览目录")?;
                let path = directory.path().join("preview");
                transfer
                    .download_item(source.conversation, message, item, &path, LIMIT)
                    .await?;
                tokio::task::spawn_blocking(move || {
                    let _directory = directory;
                    decode(&path)
                })
                .await
                .map_err(|_| "图片无法预览；可以保存原文件。")?
            },
            move |result| {
                Action::Files(FileAction::Viewer(ViewerAction::Loaded(
                    message, item, result,
                )))
            },
        )
    }

    pub(super) fn viewer_update(&mut self, action: ViewerAction) -> Task<Action> {
        let Some(viewer) = &mut self.files.viewer else {
            return Task::none();
        };
        match action {
            ViewerAction::Loaded(message, item, result) => {
                let source = viewer.attachment.source;
                if (source.message, source.item) != (message, item) {
                    return Task::none();
                }
                match result {
                    Ok(handle) => {
                        viewer.content = Content::Shown(handle);
                        if !viewer.choosing && viewer.saving.is_none() {
                            viewer.status = format!(
                                "{} · {:.1} KiB",
                                viewer.attachment.name,
                                viewer.attachment.size as f64 / 1024.
                            );
                        }
                    }
                    Err(reason) => {
                        viewer.content = Content::Failed;
                        viewer.status = reason;
                    }
                }
            }
            ViewerAction::Zoom(zoom) => viewer.zoom = zoom,
            ViewerAction::Copy => {
                if let Content::Shown(Handle::Rgba {
                    width,
                    height,
                    pixels,
                    ..
                }) = &viewer.content
                    && let Some(image) =
                        ::image::RgbaImage::from_raw(*width, *height, pixels.to_vec())
                    && let Err(reason) = self.files.clipboard.copy_image(image)
                {
                    self.fail(reason);
                }
            }
            ViewerAction::Save => {
                viewer.choosing = true;
                let source = viewer.attachment.source;
                return self.choose_destination(source.message, source.item);
            }
        }
        Task::none()
    }

    pub(super) fn viewer_choosing(&mut self, choosing: bool) {
        if let Some(viewer) = &mut self.files.viewer {
            viewer.choosing = choosing;
        }
    }

    pub(super) fn viewer_saving(&mut self, source: DownloadSource, started: &Result<u64, String>) {
        if let Some(viewer) = &mut self.files.viewer
            && viewer.attachment.source == source
            && viewer.choosing
        {
            viewer.choosing = false;
            viewer.saving = started.as_ref().ok().copied();
            if viewer.saving.is_some() {
                viewer.status = "正在下载…".into();
            }
        }
    }

    /// 从预览开始的保存结束后更新状态文字。
    pub(crate) fn sync_viewer(&mut self) {
        let Some(viewer) = &mut self.files.viewer else {
            return;
        };
        let Some(task) = viewer.saving.and_then(|id| self.files.downloads.task(id)) else {
            return;
        };
        if !task.running() {
            viewer.saving = None;
            viewer.status = match task.status() {
                downloads::Status::Complete => format!("已保存到 {}", task.path.display()),
                downloads::Status::Failed(reason) => reason,
                _ => task.description(),
            };
        }
    }

    pub(crate) fn drop_viewer(&mut self) {
        self.files.viewer = None;
    }

    /// 正在查看的附件所属的消息。
    pub(crate) fn viewed_message(&self) -> Option<i64> {
        let viewer = self.files.viewer.as_ref()?;
        Some(viewer.attachment.source.message)
    }

    pub(crate) fn viewer_dialog(&self) -> Ui<'_> {
        let kit = self.kit();
        let Some(viewer) = &self.files.viewer else {
            return space::vertical().height(0).into();
        };
        let colors = kit.colors();
        let sizes = &kit.metrics().compose;
        let radius = kit.metrics().radius.small;
        let source = viewer.attachment.source;
        let send = |action| Action::Files(FileAction::Viewer(action));
        let status = kit.secondary(viewer.status.as_str(), Size::Meta);
        let summary = self.files.downloads.summary(source);
        let tasks = (!summary.is_empty()).then(|| {
            kit::press(kit.text(summary, Size::Body))
                .padding([3, 9])
                .on_press_at(move |spot| {
                    Action::Files(FileAction::Saving(DownloadAction::Menu(source, spot)))
                })
                .paint(move |status, focused| kit::Face {
                    background: Some(
                        rgb(if status == kit::Status::Idle {
                            colors.subtle
                        } else {
                            colors.selected
                        })
                        .into(),
                    ),
                    border: border::rounded(radius).width(1).color(rgb(if focused {
                        colors.focus
                    } else {
                        colors.border
                    })),
                    ..kit::Face::default()
                })
        });
        let idle = !viewer.choosing && viewer.saving.is_none();
        let save = idle.then(|| send(ViewerAction::Save));
        if !viewer.attachment.picture {
            let buttons = row![space::horizontal()]
                .push(tasks)
                .push(kit.button("保存文件", Look::Primary).on_press_maybe(save))
                .spacing(f32::from(sizes.attachment_tool_spacing));
            let body = column![status, space::vertical(), buttons]
                .spacing(f32::from(kit.metrics().dialog.spacing))
                .padding(f32::from(kit.metrics().dialog.padding))
                .height(Fill);
            return kit.dialog_box(
                column![kit.dialog_title("附件详情", None), body],
                f32::from(DETAILS_WIDTH),
                DETAILS_HEIGHT,
            );
        }
        let tool = |icon, label: &'static str, action: Option<Action>| {
            let ink = if action.is_some() {
                colors.text_secondary
            } else {
                colors.text_muted
            };
            kit::press(
                row![
                    kit.glyph(icon, sizes.attachment_tool_icon, rgb(ink)),
                    kit.tinted(
                        label,
                        Size::Body,
                        if action.is_some() {
                            colors.text
                        } else {
                            colors.text_muted
                        }
                    )
                ]
                .spacing(3)
                .align_y(Center),
            )
            .height(f32::from(kit.metrics().control.button) + 8.)
            .padding(iced::Padding::new(0.).left(9).right(11))
            .on_press_maybe(action)
            .paint(move |status, focused| kit::Face {
                background: matches!(status, kit::Status::Hovered | kit::Status::Pressed)
                    .then(|| rgb(colors.canvas_hover).into()),
                border: border::rounded(radius)
                    .width(if focused { 1 } else { 0 })
                    .color(rgb(colors.focus)),
                ..kit::Face::default()
            })
        };
        let loaded = viewer.loaded();
        let (label, zoom) = if viewer.zoom == 0. {
            ("实际尺寸", 1.)
        } else {
            ("适应窗口", 0.)
        };
        let tools = row![
            tool(
                icon!("window-maximize"),
                label,
                loaded.then(|| send(ViewerAction::Zoom(zoom)))
            ),
            tool(
                icon!("copy"),
                "复制",
                loaded.then(|| send(ViewerAction::Copy))
            ),
            space::horizontal()
        ]
        .push(tasks)
        .push(tool(icon!("file"), "保存", save))
        .spacing(f32::from(sizes.attachment_tool_spacing))
        .align_y(Center);
        let picture: Ui<'_> = match viewer.handle() {
            Some(handle) => canvas(Picture {
                handle: handle.clone(),
                zoom: viewer.zoom,
                bar: rgb(colors.text_muted),
            })
            .width(Fill)
            .height(Fill)
            .into(),
            None => space::vertical().height(Fill).into(),
        };
        let viewport = container(picture)
            .width(Fill)
            .height(Fill)
            .clip(true)
            .style(move |_| container::background(rgb(colors.scrim)));
        let body = column![status, viewport, tools]
            .spacing(f32::from(kit.metrics().dialog.spacing))
            .padding(f32::from(kit.metrics().dialog.padding))
            .height(Fill);
        kit.dialog_box(
            column![kit.dialog_title("图片预览", None), body],
            f32::from(kit.metrics().dialog.wide_width),
            Length::Fixed(PREVIEW_HEIGHT),
        )
    }
}

/// 可缩放、可拖动的图片。
struct Picture {
    handle: Handle,
    zoom: f32,
    bar: iced::Color,
}

#[derive(Default)]
struct Pan {
    /// 视口左上角在放大后图片中的位置。
    offset: Vector,
    grabbed: Option<Point>,
}

impl Picture {
    fn size(&self) -> iced::Size {
        match &self.handle {
            Handle::Rgba { width, height, .. } => iced::Size::new(*width as f32, *height as f32),
            _ => iced::Size::ZERO,
        }
    }

    /// 适应窗口时只缩小，不放大。
    fn scale(&self, view: iced::Size) -> f32 {
        if self.zoom > 0. {
            return self.zoom;
        }
        let size = self.size();
        (view.width / size.width)
            .min(view.height / size.height)
            .min(1.)
    }
}

/// 把偏移限制在图片范围内；图片比视口小时居中。
fn settle(offset: f32, picture: f32, view: f32) -> f32 {
    if picture <= view {
        (picture - view) / 2.
    } else {
        offset.clamp(0., picture - view)
    }
}

/// 缩放后让指针下的图片内容保持不动。
fn anchor(offset: f32, pointer: f32, ratio: f32) -> f32 {
    (offset + pointer) * ratio - pointer
}

impl canvas::Program<Action> for Picture {
    type State = Pan;

    fn update(
        &self,
        pan: &mut Pan,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        let view = bounds.size();
        let scale = self.scale(view);
        let size = self.size() * scale;
        pan.offset = Vector::new(
            settle(pan.offset.x, size.width, view.width),
            settle(pan.offset.y, size.height, view.height),
        );
        let iced::Event::Mouse(event) = event else {
            return None;
        };
        match event {
            mouse::Event::WheelScrolled { delta } => {
                let pointer = cursor.position_in(bounds)?;
                let notches = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y,
                    mouse::ScrollDelta::Pixels { y, .. } => *y / 60.,
                };
                let next = (scale * 1.2f32.powf(notches)).clamp(0.05, 4.);
                let ratio = next / scale;
                pan.offset = Vector::new(
                    anchor(pan.offset.x, pointer.x, ratio),
                    anchor(pan.offset.y, pointer.y, ratio),
                );
                let zoom = Action::Files(FileAction::Viewer(ViewerAction::Zoom(next)));
                Some(canvas::Action::publish(zoom).and_capture())
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                pan.grabbed = Some(cursor.position_in(bounds)?);
                Some(canvas::Action::capture())
            }
            mouse::Event::CursorMoved { .. } => {
                let from = pan.grabbed?;
                let to = cursor.position_from(bounds.position())?;
                pan.offset = pan.offset + (from - to);
                pan.grabbed = Some(to);
                Some(canvas::Action::request_redraw().and_capture())
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                pan.grabbed.take()?;
                Some(canvas::Action::request_redraw())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        pan: &Pan,
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let view = bounds.size();
        let size = self.size() * self.scale(view);
        let offset = Vector::new(
            settle(pan.offset.x, size.width, view.width),
            settle(pan.offset.y, size.height, view.height),
        );
        let mut frame = canvas::Frame::new(renderer, view);
        frame.draw_image(
            Rectangle::new(Point::new(-offset.x, -offset.y), size),
            canvas::Image::new(self.handle.clone()),
        );
        let mut bars = canvas::Frame::new(renderer, view);
        let mut bar = |at: Point, extent: iced::Size| {
            let path = canvas::Path::rounded_rectangle(at, extent, 3.into());
            bars.fill(&path, self.bar);
        };
        if size.width > view.width {
            let length = (view.width * view.width / size.width).max(24.);
            let at = offset.x / (size.width - view.width) * (view.width - length);
            bar(
                Point::new(at, view.height - 8.),
                iced::Size::new(length, 6.),
            );
        }
        if size.height > view.height {
            let length = (view.height * view.height / size.height).max(24.);
            let at = offset.y / (size.height - view.height) * (view.height - length);
            bar(Point::new(view.width - 8., at), iced::Size::new(6., length));
        }
        vec![frame.into_geometry(), bars.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        pan: &Pan,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if pan.grabbed.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_rejects_other_files_and_oversized_pictures() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("preview");
        std::fs::write(&file, b"not a picture").unwrap();
        assert!(decode(&file).is_err());
        let save = |image: ::image::RgbaImage| {
            image
                .save_with_format(&file, ::image::ImageFormat::Png)
                .unwrap()
        };
        save(::image::RgbaImage::new(16, 8));
        assert!(decode(&file).is_ok());
        save(::image::RgbaImage::new(4001, 4000));
        assert!(decode(&file).unwrap_err().contains("尺寸过大"));
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_small_pictures_centred() {
        let offset = anchor(30., 50., 1.2);
        assert!(((offset + 50.) / 1.2 - 80.).abs() < 0.001);
        assert_eq!(settle(10., 40., 100.), -30.);
        assert_eq!(settle(500., 300., 100.), 200.);
    }
}
