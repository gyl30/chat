use super::{Effect, FAST, Face, Fade, Glyph, Kit, SLOW, STANDARD, Size, Ui, animate, skin::color};
use crate::{Action, App, appearance::rgb, view::margins};
use iced::{
    Center, Color, Event, Fill, FillPortion, Point, Rectangle, Renderer, Subscription, Theme,
    border, mouse,
    widget::{canvas, column, container, mouse_area, row, space, text},
    window,
};
use std::time::{Duration, Instant};

/// 窗口中央短暂出现的提示。
#[derive(Clone, Debug, Default)]
pub struct Toast {
    text: String,
    error: bool,
    fade: Fade,
    /// 到这一刻开始淡出；指针停在提示上时为 None。
    until: Option<Instant>,
}

#[derive(Clone, Copy, Debug)]
pub enum ToastEvent {
    Expire,
    Hover(bool),
}

impl App {
    pub(crate) fn notify(&mut self, message: impl Into<String>) {
        self.show_toast(message.into(), false);
    }

    pub(crate) fn fail(&mut self, message: impl Into<String>) {
        self.show_toast(message.into(), true);
    }

    #[cfg(test)]
    pub(crate) fn message(&self) -> &str {
        if self.user == 0 {
            &self.status
        } else {
            &self.toast.text
        }
    }

    fn show_toast(&mut self, message: String, error: bool) {
        if message.is_empty() {
            return;
        }
        if self.user == 0 {
            self.status = message;
            self.status_error = error;
            return;
        }
        let base = if error { 4000 } else { 2000 };
        let hold = base + 40 * message.encode_utf16().count() as u64;
        self.toast.text = message;
        self.toast.error = error;
        self.toast.until = Some(Instant::now() + Duration::from_millis(hold));
        self.toast.fade.go(true, self.motion(STANDARD));
    }

    pub(crate) fn toast_expiry(&self) -> Subscription<Action> {
        if self.toast.fade.is_open() && self.toast.until.is_some() {
            iced::time::every(Duration::from_millis(100)).map(|_| Action::Toast(ToastEvent::Expire))
        } else {
            Subscription::none()
        }
    }

    pub(crate) fn toast_update(&mut self, event: ToastEvent) {
        match event {
            ToastEvent::Expire => {
                if self
                    .toast
                    .until
                    .is_some_and(|until| until <= Instant::now())
                {
                    self.toast.fade.go(false, self.motion(SLOW));
                }
            }
            ToastEvent::Hover(true) => {
                self.toast.until = None;
                self.toast.fade.go(true, self.motion(FAST));
            }
            ToastEvent::Hover(false) => {
                self.toast.until = Some(Instant::now() + Duration::from_millis(2000));
            }
        }
    }

    pub(crate) fn toast_layer(&self) -> Option<Ui<'_>> {
        let toast = &self.toast;
        if !toast.fade.visible() {
            return None;
        }
        let kit = self.kit();
        let fade = toast.fade;
        let popup = &kit.metrics().popup;
        let face = kit.toast_face(toast.error);
        let ink = face.text.unwrap_or(Color::WHITE);
        let label = kit
            .text(toast.text.as_str(), Size::Body)
            .align_x(Center)
            .style(move |_| text::Style {
                color: Some(ink.scale_alpha(fade.value())),
            });
        let card = container(label)
            .padding(margins(popup.toast_margins))
            .max_width(f32::from(popup.toast_max_width))
            .style(move |_| {
                let mut style = face.container();
                style.background = style.background.map(|fill| fill.scale_alpha(fade.value()));
                style.border.color = style.border.color.scale_alpha(fade.value());
                style
            });
        let card = mouse_area(card)
            .on_enter(Action::Toast(ToastEvent::Hover(true)))
            .on_exit(Action::Toast(ToastEvent::Hover(false)));
        Some(
            container(animate(card, fade, Effect::Fade))
                .center(Fill)
                .into(),
        )
    }
}

impl Kit {
    fn toast_face(self, error: bool) -> Face {
        let c = self.colors();
        let radius = self.metrics().radius.large;
        let danger = Some(rgb(c.danger).into());
        match self.classic() {
            Some(skin) if error => Face {
                background: danger,
                text: Some(Color::WHITE),
                border: border::rounded(radius)
                    .width(1)
                    .color(color(skin.toast_error)),
                ..Face::default()
            },
            Some(skin) => skin.toast.face(radius),
            None => Face {
                background: if error {
                    danger
                } else {
                    Some(Color::from_rgba8(28, 28, 32, 232. / 255.).into())
                },
                border: border::rounded(radius),
                ..Face::default()
            },
        }
    }

    /// 列表为空时居中显示的图标、说明、提示和可选按钮。
    pub(crate) fn empty_state<'a>(
        self,
        icon: Option<Glyph>,
        message: &'a str,
        hint: &'a str,
        actions: Vec<Ui<'a>>,
    ) -> Ui<'a> {
        let c = self.colors();
        let sizes = &self.metrics().dialog;
        let mut content = column![space::vertical().height(FillPortion(2))]
            .width(Fill)
            .height(Fill)
            .align_x(Center)
            .spacing(f32::from(sizes.empty_spacing))
            .padding(margins(sizes.empty_margins));
        if let Some(icon) = icon {
            content = content.push(self.glyph(icon, sizes.empty_glyph, rgb(c.text_muted)));
        }
        content = content.push(
            self.semibold(message, Size::Title)
                .color(rgb(c.text_secondary))
                .align_x(Center),
        );
        if !hint.is_empty() {
            content = content.push(self.muted(hint, Size::Meta).align_x(Center));
        }
        if !actions.is_empty() {
            content = content.push(
                container(row(actions).spacing(f32::from(sizes.empty_action_gap)))
                    .padding(iced::Padding::ZERO.top(f32::from(sizes.empty_action_gap))),
            );
        }
        content
            .push(space::vertical().height(FillPortion(3)))
            .into()
    }

    /// 旋转的加载指示。等待 300 毫秒仍未完成才出现。
    pub(crate) fn loading<'a>(self, message: &'a str) -> Ui<'a> {
        let sizes = &self.metrics().dialog;
        let arc = canvas(Spinner {
            color: rgb(self.colors().accent),
            stroke: f32::from(sizes.loading_stroke),
        })
        .width(f32::from(sizes.loading_arc))
        .height(f32::from(sizes.loading_arc));
        row![arc]
            .push((!message.is_empty()).then(|| self.secondary(message, Size::Body)))
            .spacing(f32::from(sizes.loading_gap))
            .padding(f32::from(sizes.loading_margin))
            .align_y(Center)
            .into()
    }
}

struct Spinner {
    color: Color,
    stroke: f32,
}

const DELAY: Duration = Duration::from_millis(300);
const TURN: f32 = 0.9;
const FRAME: Duration = Duration::from_millis(33);

impl canvas::Program<Action> for Spinner {
    type State = Option<Instant>;

    fn update(
        &self,
        started: &mut Self::State,
        event: &Event,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        let begun = *started.get_or_insert(*now);
        Some(canvas::Action::request_redraw_at(
            (*now + FRAME).max(begun + DELAY),
        ))
    }

    fn draw(
        &self,
        started: &Self::State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let elapsed = started.map_or(Duration::ZERO, |at| at.elapsed());
        if elapsed < DELAY {
            return Vec::new();
        }
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let turn = (elapsed - DELAY).as_secs_f32() / TURN;
        let start = iced::Radians(turn * std::f32::consts::TAU);
        let arc = canvas::Path::new(|path| {
            path.arc(canvas::path::Arc {
                center: Point::new(bounds.width / 2., bounds.height / 2.),
                radius: (bounds.width - self.stroke) / 2.,
                start_angle: start,
                end_angle: start + iced::Radians(1.5 * std::f32::consts::PI),
            });
        });
        frame.stroke(
            &arc,
            canvas::Stroke::default()
                .with_color(self.color)
                .with_width(self.stroke)
                .with_line_cap(canvas::LineCap::Round),
        );
        vec![frame.into_geometry()]
    }
}
