mod board;
mod surface;
mod toolbar;

use crate::{
    Action, App,
    kit::{Look, Size as TextSize},
    view::Ui,
};
use board::{Board, Input, Request};
use chat_ui_media::{
    annotation::{self, Area, COLORS, Point},
    clipboard::Owner,
    screen::{self, Shot},
};
use iced::{
    Color, Fill, Font, Size, Subscription, Task, border,
    widget::{column, container, image::Handle, operation, text_input},
    window,
};
use image::RgbaImage;
use std::sync::{Arc, Weak};
use std::time::Duration;
use surface::{Place, Surface};

const EDITOR: &str = "capture-text";

#[derive(Default)]
pub(crate) struct Capture {
    session: Option<Session>,
    clipboard_owner: Owner,
    /// 截图已经结束、还没有关闭的窗口。
    closing: Vec<window::Id>,
}

struct Session {
    user: i64,
    conversation: i64,
    ticket: Arc<()>,
    screens: Vec<Screen>,
    saving: bool,
    failed: bool,
}

struct Screen {
    window: window::Id,
    board: Board,
    tiles: Vec<(Handle, Area)>,
}

#[derive(Clone, Debug)]
pub(crate) enum CaptureAction {
    Ready(Weak<()>, f32, Result<Option<Vec<Shot>>, ()>),
    Resized(window::Id, Size),
    Board(window::Id, Input),
    Request(window::Id, Request),
    Saved(Weak<()>, Result<bool, ()>),
    /// 关闭保存失败的提示。
    Dismiss,
}

impl Capture {
    pub(crate) fn cancel(&mut self) {
        if let Some(session) = self.session.take() {
            self.closing
                .extend(session.screens.iter().map(|screen| screen.window));
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.session.is_some()
    }

    fn screen(&mut self, window: window::Id) -> Option<&mut Screen> {
        let session = self.session.as_mut().filter(|session| !session.saving)?;
        session.screens.iter_mut().find(|s| s.window == window)
    }

    fn is_current(&self, ticket: &Weak<()>) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| ticket.ptr_eq(&Arc::downgrade(&session.ticket)))
    }

    /// 只能在一个屏幕上选取，其余屏幕锁定到选区清除为止。
    fn lock_others(&mut self, window: window::Id) {
        let Some(session) = &mut self.session else {
            return;
        };
        let selected = session
            .screens
            .iter()
            .any(|s| s.window == window && s.board.selection.is_some());
        for screen in &mut session.screens {
            if screen.window != window {
                screen.board.locked = selected;
            }
        }
    }
}

impl App {
    pub(crate) fn start_capture(&mut self) -> Task<Action> {
        if self.capture.active() || self.timeline.id == 0 || self.user == 0 {
            return Task::none();
        }
        let ticket = Arc::new(());
        let weak = Arc::downgrade(&ticket);
        self.capture.session = Some(Session {
            user: self.user,
            conversation: self.timeline.id,
            ticket,
            screens: vec![],
            saving: false,
            failed: false,
        });
        // 先让截图按钮画回松开的样子，截到的图里才不会留下按下的颜色。
        let grab = || async {
            tokio::time::sleep(Duration::from_millis(60)).await;
            screen::grab().await
        };
        self.with_window(move |main| {
            window::scale_factor(main).then(move |scale| {
                let ticket = weak.clone();
                Task::perform(grab(), move |result| {
                    let result = result.map_err(|_| ());
                    Action::Capture(CaptureAction::Ready(ticket, scale, result))
                })
            })
        })
    }

    pub(crate) fn capture_events(&self) -> Subscription<Action> {
        if !self.capture.active() {
            return Subscription::none();
        }
        window::events().filter_map(|(window, event)| {
            let action = match event {
                window::Event::Opened { size, .. } | window::Event::Resized(size) => {
                    CaptureAction::Resized(window, size)
                }
                window::Event::CloseRequested => CaptureAction::Request(window, Request::Cancel),
                _ => return None,
            };
            Some(Action::Capture(action))
        })
    }

    pub(crate) fn close_capture_windows(&mut self) -> Task<Action> {
        if self.capture.closing.is_empty() {
            return Task::none();
        }
        Task::batch(self.capture.closing.drain(..).map(window::close))
            .chain(self.with_window(window::gain_focus))
    }

    fn open_capture(&mut self, scale: f32, shots: Vec<Shot>) -> Task<Action> {
        let Some(session) = &mut self.capture.session else {
            return Task::none();
        };
        let focused = shots.iter().position(|s| s.pointer.is_some()).unwrap_or(0);
        let mut tasks = vec![];
        for (index, shot) in shots.into_iter().enumerate() {
            let scale = scale * chat_ui_media::scale::UiScale::factor();
            let settings = overlay_window(shot.monitor, scale);
            let pointer = shot
                .pointer
                .map(|(x, y)| Point::from_xy(x as f32 / scale, y as f32 / scale));
            let size = Size::new(
                shot.image.width() as f32 / scale,
                shot.image.height() as f32 / scale,
            );
            let (window, opened) = window::open(settings);
            session.screens.push(Screen {
                window,
                tiles: surface::tiles(&shot.image),
                board: Board::new(shot.image, size, pointer),
            });
            tasks.push(cover(opened, shot.monitor, index == focused));
        }
        Task::batch(tasks)
    }

    pub(crate) fn capture_update(&mut self, action: CaptureAction) -> Task<Action> {
        match action {
            CaptureAction::Ready(ticket, scale, result) => {
                if self.capture.is_current(&ticket) {
                    match result {
                        Ok(Some(shots)) => return self.open_capture(scale, shots),
                        Ok(None) => self.capture.cancel(),
                        Err(()) => {
                            self.capture.cancel();
                            self.fail("当前桌面未能提供截图，可使用系统截图后在输入框中粘贴图片");
                        }
                    }
                }
            }
            CaptureAction::Resized(window, size) => {
                if let Some(screen) = self.capture.screen(window)
                    && size.width > 0.
                    && size.height > 0.
                {
                    screen.board.resize(size);
                }
            }
            CaptureAction::Board(window, input) => {
                let Some(screen) = self.capture.screen(window) else {
                    return Task::none();
                };
                let editing = screen.board.editor.is_some();
                let request = screen.board.update(input);
                let editing = !editing && screen.board.editor.is_some();
                self.capture.lock_others(window);
                if let Some(request) = request {
                    return self.finish_capture(window, request);
                }
                if editing {
                    return operation::focus(EDITOR).chain(operation::move_cursor_to_end(EDITOR));
                }
            }
            CaptureAction::Request(window, Request::Cancel) => {
                if self.capture.screen(window).is_some() {
                    self.capture.cancel();
                }
            }
            CaptureAction::Request(window, request) => {
                let screen = self.capture.screen(window);
                if let Some(request) = screen.and_then(|screen| screen.board.request(request)) {
                    return self.finish_capture(window, request);
                }
            }
            CaptureAction::Saved(ticket, result) => {
                if self.capture.is_current(&ticket) {
                    if result == Ok(true) {
                        self.capture.cancel();
                    } else if let Some(session) = &mut self.capture.session {
                        session.saving = false;
                        session.failed = result.is_err();
                    }
                }
            }
            CaptureAction::Dismiss => {
                if let Some(session) = &mut self.capture.session {
                    session.failed = false;
                }
            }
        }
        Task::none()
    }

    fn finish_capture(&mut self, window: window::Id, request: Request) -> Task<Action> {
        let image = self.capture.screen(window).and_then(|s| s.board.render());
        let Some(session) = &mut self.capture.session else {
            return Task::none();
        };
        let same_chat = session.user == self.user && session.conversation == self.timeline.id;
        match (request, image) {
            (Request::Cancel, _) | (_, None) => self.capture.cancel(),
            (Request::Finish, Some(image)) if same_chat => {
                self.capture.cancel();
                return self.stage_image(image);
            }
            (Request::Finish | Request::Copy, Some(image)) => {
                self.capture.cancel();
                if let Err(error) = self.capture.clipboard_owner.copy_image(image) {
                    self.fail(error);
                } else if request == Request::Finish {
                    self.notify("会话已变化，截图已复制到剪贴板");
                }
            }
            (Request::Save, Some(image)) => {
                session.saving = true;
                let ticket = Arc::downgrade(&session.ticket);
                let image = Arc::new(image);
                let name = chrono::Local::now().format("截图_%Y%m%d_%H%M%S.png");
                let dialog = annotation::dialog(&name.to_string());
                return window::run(window, move |parent| dialog.set_parent(parent)).then(
                    move |dialog| {
                        let done = ticket.clone();
                        Task::perform(
                            annotation::save(dialog, image.clone(), ticket.clone()),
                            move |result| {
                                Action::Capture(CaptureAction::Saved(
                                    done.clone(),
                                    result.map_err(|_| ()),
                                ))
                            },
                        )
                    },
                );
            }
        }
        Task::none()
    }

    pub(crate) fn window_view(&self, window: window::Id) -> Ui<'_> {
        let capture = self.capture.session.as_ref().and_then(|session| {
            let screen = session.screens.iter().find(|s| s.window == window)?;
            Some(self.capture_view(session, screen))
        });
        match capture {
            Some(view) => view,
            None if self.main_window == Some(window) => self.view(),
            None => iced::widget::space::horizontal().into(),
        }
    }

    fn capture_view<'a>(&self, session: &Session, screen: &'a Screen) -> Ui<'a> {
        let Screen {
            window,
            board,
            tiles,
        } = screen;
        let kit = self.kit();
        let mut places = vec![];
        let mut children = vec![];
        if board.selection.is_some() && !board.dragging() {
            places.push(Place::Toolbar);
            children.push(toolbar::view(kit, board, *window));
        }
        if let Some(editor) = &board.editor {
            let (at, view) = text_editor(editor, board.size, *window);
            places.push(Place::At(at));
            children.push(view);
        }
        if session.failed {
            let content = column![
                kit.semibold("保存截图", TextSize::Title),
                kit.text("无法保存到这个位置。", TextSize::Body),
                container(
                    kit.button("确定", Look::Primary)
                        .on_press(Action::Capture(CaptureAction::Dismiss))
                )
                .align_right(Fill)
            ]
            .spacing(16);
            let width = f32::from(kit.metrics().dialog.narrow_width);
            places.push(Place::Center);
            children.push(kit.dialog_box(container(content).padding(20), width, iced::Shrink));
        }
        let surface = Surface {
            board,
            tiles,
            window: *window,
            places,
            children,
            blocked: session.saving || session.failed,
        };
        container(surface)
            .center(Fill)
            .style(|_| container::background(Color::BLACK))
            .into()
    }
}

/// 输入框没有边框，文字的基线与提交后的标注相同。
fn text_editor<'a>(
    editor: &board::TextEditor,
    screen: Size,
    window: window::Id,
) -> (Point, Ui<'a>) {
    let line = editor.line();
    let height = (line.ascent + line.descent).ceil();
    let above = (height - line.ascent - line.descent) / 2. + line.ascent;
    let frame = editor.frame(screen);
    let [r, g, b] = COLORS[editor.style.color];
    let color = Color::from_rgb8(r, g, b);
    let field = text_input("", &editor.text)
        .id(EDITOR)
        .font(Font::DEFAULT)
        .size(editor.pixels)
        .line_height(iced::Pixels(height))
        .padding(0)
        .width(frame.width - board::EDITOR_MARGIN)
        .on_input(move |text| Action::Capture(CaptureAction::Board(window, Input::Text(text))))
        .style(move |_, _| text_input::Style {
            background: Color::TRANSPARENT.into(),
            border: border::rounded(0),
            icon: color,
            placeholder: color,
            value: color,
            selection: surface::ACCENT.scale_alpha(0.3),
        });
    let at = Point::from_xy(editor.baseline.x, (editor.baseline.y - above).round());
    (at, field.into())
}

fn overlay_window(monitor: Option<screen::Monitor>, scale: f32) -> window::Settings {
    let mut settings = window::Settings {
        decorations: false,
        resizable: false,
        exit_on_close_request: false,
        level: window::Level::AlwaysOnTop,
        fullscreen: monitor.is_none(),
        ..window::Settings::default()
    };
    if let Some(monitor) = monitor {
        let density = scale / chat_ui_media::scale::UiScale::factor();
        settings.position = window::Position::Specific(iced::Point::new(
            monitor.x as f32 / density,
            monitor.y as f32 / density,
        ));
        settings.size = Size::new(monitor.width as f32 / scale, monitor.height as f32 / scale);
    }
    settings
}

#[cfg(target_os = "linux")]
fn cover(opened: Task<window::Id>, monitor: Option<screen::Monitor>, focus: bool) -> Task<Action> {
    opened.then(move |window| {
        let Some(monitor) = monitor else {
            return Task::none();
        };
        window::raw_id::<Action>(window)
            .then(move |raw| Task::future(screen::cover(raw, monitor, focus)).discard())
    })
}

#[cfg(not(target_os = "linux"))]
fn cover(opened: Task<window::Id>, _: Option<screen::Monitor>, focus: bool) -> Task<Action> {
    opened.then(move |window| {
        if focus {
            window::gain_focus(window)
        } else {
            Task::none()
        }
    })
}

fn handle(image: RgbaImage) -> Handle {
    Handle::from_rgba(image.width(), image.height(), image.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shots(count: usize) -> Vec<Shot> {
        let shot = |index| Shot {
            image: Arc::new(RgbaImage::new(200, 100)),
            monitor: Some(screen::Monitor {
                x: index as i32 * 200,
                y: 0,
                width: 200,
                height: 100,
            }),
            pointer: None,
        };
        (0..count).map(shot).collect()
    }

    fn capturing(screens: usize) -> (App, Vec<window::Id>) {
        let mut app = App {
            user: 5,
            ..App::default()
        };
        app.timeline.id = 1;
        drop(app.start_capture());
        let ticket = Arc::downgrade(&app.capture.session.as_ref().unwrap().ticket);
        let ready = CaptureAction::Ready(ticket, 1., Ok(Some(shots(screens))));
        drop(app.capture_update(ready));
        let windows = app.capture.session.as_ref().unwrap().screens.iter();
        let windows = windows.map(|screen| screen.window).collect();
        (app, windows)
    }

    fn select(app: &mut App, window: window::Id) {
        for input in [
            Input::Press(Point::from_xy(10., 10.)),
            Input::Move(Point::from_xy(59., 39.)),
            Input::Release,
        ] {
            drop(app.capture_update(CaptureAction::Board(window, input)));
        }
    }

    #[test]
    fn selecting_on_one_screen_locks_the_others_until_it_is_cleared() {
        let (mut app, windows) = capturing(3);
        select(&mut app, windows[1]);
        let locked = |app: &App| -> Vec<bool> {
            let screens = &app.capture.session.as_ref().unwrap().screens;
            screens.iter().map(|screen| screen.board.locked).collect()
        };
        assert_eq!(locked(&app), [true, false, true]);
        select(&mut app, windows[0]);
        assert!(
            app.capture
                .screen(windows[0])
                .unwrap()
                .board
                .selection
                .is_none()
        );
        drop(app.capture_update(CaptureAction::Board(windows[1], Input::Context)));
        assert_eq!(locked(&app), [false; 3]);
        drop(app.capture_update(CaptureAction::Board(windows[2], Input::Context)));
        assert!(!app.capture.active());
        assert_eq!(app.capture.closing, windows);
    }

    #[test]
    fn late_images_of_a_canceled_capture_are_dropped() {
        let (mut app, windows) = capturing(1);
        let stale = Arc::downgrade(&app.capture.session.as_ref().unwrap().ticket);
        drop(app.capture_update(CaptureAction::Request(windows[0], Request::Cancel)));
        drop(app.start_capture());
        drop(app.capture_update(CaptureAction::Ready(stale, 1., Ok(Some(shots(1))))));
        assert!(app.capture.active());
        assert!(app.capture.session.as_ref().unwrap().screens.is_empty());
    }

    #[test]
    fn overlay_windows_use_logical_sizes_on_scaled_screens() {
        let monitor = screen::Monitor {
            x: 2560,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let settings = overlay_window(Some(monitor), 2.);
        assert_eq!(settings.size, Size::new(1280., 720.));
        assert!(!settings.fullscreen);
        assert!(overlay_window(None, 1.).fullscreen);
    }
}
