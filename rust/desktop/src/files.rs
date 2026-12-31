mod saving;
pub(crate) mod state;
pub(crate) mod strip;
mod uploads;
mod viewer;

use super::*;
use crate::appearance::rgb;
use chat_client::{DownloadSource, Upload};
use chat_ui_media::{
    clipboard::{self, Clip, is_picture},
    downloads::{self, Downloads},
};
use iced::widget::image::Handle;
use std::{path::PathBuf, sync::Arc};

pub(crate) use saving::DownloadAction;
pub(crate) use uploads::UploadAction;
pub(crate) use viewer::ViewerAction;

/// 消息列表中图片的最大尺寸，发送中的图片按它生成缩略图。
const THUMBNAIL: (u32, u32) = (320, 240);

#[derive(Default)]
pub(super) struct Files {
    pub downloads: Downloads,
    pub uploads: uploads::Uploads,
    pub strips: strip::Strips,
    viewer: Option<viewer::Viewer>,
    clipboard: clipboard::Owner,
    paste: Option<PendingPaste>,
    /// 正拖着文件经过窗口。
    hovering: bool,
    dropped: Vec<PathBuf>,
}

/// 正在读取剪贴板。期间按下的发送键在读完后生效。
struct PendingPaste {
    room: i64,
    send: bool,
}

/// 读取结果中的临时目录和图片不能复制，经由共享指针交回主线程。
#[derive(Clone)]
pub(super) struct Pasted(Arc<std::sync::Mutex<Option<Clip>>>);

impl std::fmt::Debug for Pasted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pasted")
    }
}

#[derive(Clone, Debug)]
pub(super) enum FileAction {
    Pick,
    Queue(i64, Vec<PathBuf>),
    /// 拖入的文件经过窗口或离开。
    Hover(bool),
    Drop(PathBuf),
    /// 一次拖放的全部文件都已收到。
    Dropped,
    Paste,
    Pasted(i64, Result<Pasted, String>),
    Staged(i64, Result<strip::Picture, String>),
    Unstage(usize),
    Upload(UploadAction),
    /// 点按附件：取消、重试或打开下载，否则显示附件详情。
    Activate(i64, Option<i64>),
    Download(i64, Option<i64>),
    DownloadAndOpen(i64),
    Saving(DownloadAction),
    Preview(i64, Option<i64>),
    Viewer(ViewerAction),
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn handle(image: ::image::RgbaImage) -> Handle {
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

impl App {
    pub(super) fn files_update(&mut self, action: FileAction) -> Task<Action> {
        let room = self.timeline.id;
        match action {
            FileAction::Pick => {
                return Task::perform(
                    rfd::AsyncFileDialog::new()
                        .set_title("发送文件或图片")
                        .pick_files(),
                    move |files| {
                        let files = files.unwrap_or_default();
                        Action::Files(FileAction::Queue(
                            room,
                            files.iter().map(|file| file.path().into()).collect(),
                        ))
                    },
                );
            }
            FileAction::Queue(target, paths) if target == room && !paths.is_empty() => {
                return self.send_files(paths);
            }
            FileAction::Queue(..) => {}
            FileAction::Hover(over) => self.files.hovering = over,
            FileAction::Drop(path) => {
                self.files.hovering = false;
                self.files.dropped.push(path);
                if self.files.dropped.len() == 1 {
                    return Task::done(Action::Files(FileAction::Dropped));
                }
            }
            FileAction::Dropped => {
                let paths = std::mem::take(&mut self.files.dropped);
                if self.in_chat() && room > 0 && !self.media.recording() {
                    return self.send_files(paths);
                }
            }
            FileAction::Paste => return self.read_clipboard(),
            FileAction::Pasted(target, result) => return self.pasted(target, result),
            FileAction::Staged(target, result) => {
                let added = result.and_then(|picture| self.files.strips.add(target, picture));
                if let Err(reason) = added {
                    self.timeline.status = reason;
                }
            }
            FileAction::Unstage(index) => self.files.strips.remove(room, index),
            FileAction::Upload(action) => return self.upload_update(action),
            FileAction::Activate(message, item) => return self.activate_file(message, item),
            FileAction::Download(message, item) => {
                return self.choose_destination(message, item, false);
            }
            FileAction::DownloadAndOpen(message) => {
                return self.choose_destination(message, None, true);
            }
            FileAction::Saving(action) => return self.saving_update(action),
            FileAction::Preview(message, item) => return self.open_viewer(message, item),
            FileAction::Viewer(action) => return self.viewer_update(action),
        }
        Task::none()
    }

    fn read_clipboard(&mut self) -> Task<Action> {
        let room = self.timeline.id;
        if !self.in_chat() || room == 0 || self.files.paste.is_some() {
            return Task::none();
        }
        self.files.paste = Some(PendingPaste { room, send: false });
        Task::perform(
            tokio::task::spawn_blocking(|| Clip::read(THUMBNAIL)),
            move |result| {
                let result = result
                    .unwrap_or_else(|_| Err("无法读取剪贴板图片".into()))
                    .map(|clip| Pasted(Arc::new(std::sync::Mutex::new(clip))));
                Action::Files(FileAction::Pasted(room, result))
            },
        )
    }

    fn pasted(&mut self, room: i64, result: Result<Pasted, String>) -> Task<Action> {
        let send = self.files.paste.take().is_some_and(|paste| paste.send);
        let clip = match result {
            Ok(Pasted(clip)) => clip.lock().unwrap_or_else(|e| e.into_inner()).take(),
            Err(reason) => {
                self.timeline.status = reason;
                return Task::none();
            }
        };
        if room != self.timeline.id || !self.in_chat() {
            return Task::none();
        }
        let task = match clip {
            Some(Clip::Text(text)) => {
                use iced::widget::text_editor::{Action as Change, Edit};
                self.edit(Change::Edit(Edit::Paste(Arc::new(text))));
                Task::none()
            }
            Some(_) if !self.may_send(room) => {
                self.timeline.status = "当前会话暂时无法发送图片".into();
                Task::none()
            }
            Some(Clip::Files(paths)) => self.send_files(paths),
            Some(Clip::Picture(picture)) => {
                if let Err(reason) = self.files.strips.add(room, (*picture).into()) {
                    self.timeline.status = reason;
                }
                Task::none()
            }
            None => Task::none(),
        };
        if send {
            task.chain(Task::done(Action::Send))
        } else {
            task
        }
    }

    /// 拖着文件经过窗口时，在消息列表左上角提示。
    pub(crate) fn drop_hint(&self) -> Option<crate::kit::Ui<'_>> {
        use iced::widget::container;
        if !self.files.hovering || !self.in_chat() || !self.can_type() {
            return None;
        }
        let kit = self.kit();
        let colors = kit.colors();
        let label = container(kit.text("松开发送文件", kit::Size::Body))
            .padding(9)
            .style(move |_| {
                container::background(rgb(colors.canvas))
                    .border(iced::border::width(1).color(rgb(colors.border)))
            });
        Some(container(label).padding(12).into())
    }

    /// 截图完成后加入待发送的图片。
    pub(crate) fn stage_image(&mut self, image: ::image::RgbaImage) -> Task<Action> {
        let room = self.timeline.id;
        Task::perform(
            tokio::task::spawn_blocking(move || {
                clipboard::Picture::stage(image, THUMBNAIL).map(strip::Picture::from)
            }),
            move |result| {
                let result = result.unwrap_or_else(|_| Err("无法处理图片".into()));
                Action::Files(FileAction::Staged(room, result))
            },
        )
    }

    /// 发送按钮：图片和文字一起处理。
    pub(crate) fn send(&mut self) -> Task<Action> {
        let room = self.timeline.id;
        if let Some(paste) = &mut self.files.paste
            && paste.room == room
        {
            paste.send = true;
            return Task::none();
        }
        let draft = self.drafts.get(&room).cloned().unwrap_or_else(|| Draft {
            conversation: room,
            ..Draft::default()
        });
        if self.files.strips.is_empty(room) {
            self.send_draft(draft);
            return Task::none();
        }
        if !self.can_post_to(room) {
            self.timeline.status = "当前会话暂时无法发送图片".into();
            return Task::none();
        }
        let pictures = self.files.strips.take(room);
        let caption = draft.picture_caption().map(str::to_owned);
        if caption.is_some() || draft.text.is_empty() {
            self.clear_sent_draft(&draft);
            self.unsaved.insert(room);
        }
        let last = pictures.len() - 1;
        let sources = pictures
            .into_iter()
            .enumerate()
            .map(|(index, picture)| uploads::Source {
                path: picture.path,
                caption: caption.clone().filter(|_| index == last),
                directory: Some(picture.directory),
                thumbnail: Some(picture.preview),
            })
            .collect();
        let task = self.queue_sources(room, draft.reply_to, sources);
        if caption.is_none() {
            self.send_draft(draft);
        }
        task
    }

    fn send_files(&mut self, paths: Vec<PathBuf>) -> Task<Action> {
        let room = self.timeline.id;
        if !self.can_post_to(room) {
            self.timeline.status = match self.posting_reason(room) {
                Some(reason) => format!("{reason}，暂时无法发送文件"),
                None => "当前会话暂时无法发送文件".into(),
            };
            return Task::none();
        }
        self.timeline.status.clear();
        let reply = self.drafts.get(&room).map_or(0, |draft| draft.reply_to);
        let sources = paths.into_iter().map(uploads::Source::file).collect();
        self.queue_sources(room, reply, sources)
    }
}
