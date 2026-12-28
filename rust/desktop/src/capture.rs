use chat_ui_media::annotation::{self, Tool};
mod canvas;
mod editor;
use chat_ui_media::{clipboard::Owner, screen};

use crate::{Action, App, Page, view::Ui};
use editor::Editor;
use iced::{Color, Point, Task, widget::image::Handle};
use image::RgbaImage;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(crate) struct Capture {
    session: Option<Session>,
    clipboard_owner: Owner,
}

struct Session {
    user: i64,
    conversation: i64,
    ticket: Arc<()>,
    editor: Option<Editor>,
}

impl Capture {
    pub(crate) fn cancel(&mut self) {
        self.session = None;
    }

    pub(crate) fn active(&self) -> bool {
        self.session.is_some()
    }
}

#[derive(Clone, Debug)]
pub(crate) enum CaptureAction {
    Ready(Arc<()>, Result<Option<Handle>, ()>),
    Tool(Tool),
    Color(Color),
    Width(u8),
    Text(String),
    Start(Point),
    Move(Point),
    End,
    Undo,
    Redo,
    Save,
    Saved(Weak<()>, Result<bool, ()>),
    Copy,
    Finish,
    Cancel,
}

impl App {
    pub(crate) fn start_capture(&mut self) -> Task<Action> {
        if self.capture.active()
            || self.timeline.id == 0
            || self.user == 0
            || self.page != Page::Chat
        {
            return Task::none();
        }
        let ticket = Arc::new(());
        self.capture.session = Some(Session {
            user: self.user,
            conversation: self.timeline.id,
            ticket: ticket.clone(),
            editor: None,
        });
        Task::perform(
            async {
                screen::grab()
                    .await
                    .map(|image| image.map(handle))
                    .map_err(|_| ())
            },
            move |result| Action::Capture(CaptureAction::Ready(ticket, result)),
        )
    }

    pub(crate) fn capture_view(&self) -> Option<Ui<'_>> {
        let session = self.capture.session.as_ref()?;
        if session.user != self.user
            || session.conversation != self.timeline.id
            || self.page != Page::Chat
        {
            return None;
        }
        Some(session.editor.as_ref()?.view().map(Action::Capture))
    }

    pub(crate) fn capture_update(&mut self, action: CaptureAction) -> Task<Action> {
        let Some(session) = self.capture.session.as_mut() else {
            return Task::none();
        };
        if session.user != self.user
            || session.conversation != self.timeline.id
            || self.page != Page::Chat
            || matches!(action, CaptureAction::Cancel)
        {
            self.capture.cancel();
            return Task::none();
        }
        match action {
            CaptureAction::Ready(ticket, result) => {
                if Arc::ptr_eq(&ticket, &session.ticket) {
                    match result {
                        Ok(Some(image)) => session.editor = Some(Editor::new(image)),
                        Ok(None) => self.capture.session = None,
                        Err(()) => {
                            self.capture.session = None;
                            self.info = "桌面未能提供截图，可用系统截图后在输入框中粘贴图片".into();
                        }
                    }
                }
            }
            CaptureAction::Saved(ticket, result) => {
                if ticket.ptr_eq(&Arc::downgrade(&session.ticket)) {
                    if let Some(editor) = &mut session.editor {
                        editor.saving = false;
                        editor.error = result.is_err().then_some("无法保存图片，请选择其他位置");
                    }
                    if result == Ok(true) {
                        self.capture.session = None;
                    }
                }
            }
            action => {
                let Some(editor) = session.editor.as_mut() else {
                    return Task::none();
                };
                if editor.saving {
                    return Task::none();
                }
                match action {
                    CaptureAction::Finish => {
                        let image = editor.export();
                        self.capture.session = None;
                        return self.stage_image(image);
                    }
                    CaptureAction::Copy => {
                        match self.capture.clipboard_owner.copy_image(editor.export()) {
                            Ok(()) => self.capture.session = None,
                            Err(_) => editor.error = Some("无法复制到剪贴板"),
                        }
                    }
                    CaptureAction::Save => {
                        editor.saving = true;
                        let ticket = Arc::downgrade(&session.ticket);
                        return Task::perform(
                            annotation::save(
                                editor.export(),
                                ticket.clone(),
                                chrono::Local::now()
                                    .format("截图_%Y%m%d_%H%M%S.png")
                                    .to_string(),
                            ),
                            move |result| {
                                Action::Capture(CaptureAction::Saved(
                                    ticket,
                                    result.map_err(|_| ()),
                                ))
                            },
                        );
                    }
                    action => editor.update(action),
                }
            }
        }
        Task::none()
    }
}

fn handle(image: RgbaImage) -> Handle {
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn pattern() -> RgbaImage {
        RgbaImage::from_fn(100, 80, |x, y| Rgba([x as u8, y as u8, 0, 255]))
    }

    fn drag(editor: &mut Editor, tool: Tool, a: Point, b: Point) {
        editor.update(CaptureAction::Tool(tool));
        editor.update(CaptureAction::Start(a));
        editor.update(CaptureAction::Move(b));
        editor.update(CaptureAction::End);
    }

    #[test]
    fn reverse_selection_preserves_source_pixels_and_can_be_undone() {
        let mut editor = Editor::new(handle(pattern()));
        drag(
            &mut editor,
            Tool::Select,
            Point::new(70., 55.),
            Point::new(10., 15.),
        );
        let crop = editor.export();
        assert_eq!(crop.dimensions(), (60, 40));
        assert_eq!(crop[(0, 0)], Rgba([10, 15, 0, 255]));
        assert_eq!(crop[(59, 39)], Rgba([69, 54, 0, 255]));
        editor.update(CaptureAction::Undo);
        assert_eq!(editor.export(), pattern());
        editor.update(CaptureAction::Redo);
        assert_eq!(editor.export(), crop);
    }

    #[test]
    fn annotations_are_baked_into_the_selected_area_and_undoable() {
        for tool in [
            Tool::Rectangle,
            Tool::Ellipse,
            Tool::Arrow,
            Tool::Pen,
            Tool::Mosaic,
            Tool::Text,
        ] {
            let mut editor = Editor::new(handle(pattern()));
            drag(
                &mut editor,
                Tool::Select,
                Point::new(10., 10.),
                Point::new(90., 70.),
            );
            let crop = editor.export();
            editor.update(CaptureAction::Text("A".into()));
            drag(
                &mut editor,
                tool,
                Point::new(20., 20.),
                Point::new(75., 60.),
            );
            let marked = editor.export();
            assert_eq!(marked.dimensions(), crop.dimensions());
            assert_eq!(marked[(0, 0)], crop[(0, 0)]);
            assert_ne!(marked.as_raw(), crop.as_raw(), "{tool:?}");
            editor.update(CaptureAction::Undo);
            assert_eq!(editor.export(), crop);
            editor.update(CaptureAction::Redo);
            assert_eq!(editor.export(), marked);
        }
    }

    #[test]
    fn canceled_and_switched_sessions_drop_late_images() {
        let mut app = App {
            user: 5,
            ..App::default()
        };
        app.timeline.id = 1;
        drop(app.start_capture());
        let stale = app.capture.session.as_ref().unwrap().ticket.clone();
        drop(app.capture_update(CaptureAction::Cancel));
        drop(app.start_capture());
        let current = app.capture.session.as_ref().unwrap().ticket.clone();
        drop(app.capture_update(CaptureAction::Ready(stale, Ok(Some(handle(pattern()))))));
        assert!(app.capture_view().is_none());
        assert!(app.capture.active());
        app.timeline.id = 2;
        drop(app.capture_update(CaptureAction::Ready(current, Ok(Some(handle(pattern()))))));
        assert!(app.capture_view().is_none());
        assert!(!app.capture.active());
    }
}
