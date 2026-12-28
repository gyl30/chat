use super::{CaptureAction, Tool, editor::Editor};
use iced::{
    Color, ContentFit, Point, Rectangle, Renderer, Size, Theme, Vector, keyboard, mouse,
    widget::canvas::{self, Event, Frame, Geometry, Path, Stroke},
};
use tiny_skia::PathSegment;

struct Fit {
    bounds: Rectangle,
    scale: f32,
}

impl Fit {
    fn new(image: Size, window: Size) -> Self {
        let size = ContentFit::Contain.fit(image, window);
        let origin = Point::new(
            (window.width - size.width) / 2.,
            (window.height - size.height) / 2.,
        );
        Self {
            bounds: Rectangle::new(origin, size),
            scale: size.width / image.width,
        }
    }

    fn point(&self, p: Point) -> Point {
        let delta = p - self.bounds.position();
        Point::new(
            (delta.x.clamp(0., self.bounds.width) / self.scale).round(),
            (delta.y.clamp(0., self.bounds.height) / self.scale).round(),
        )
    }
}

fn shortcut(
    tool: Tool,
    key: keyboard::Key<&str>,
    modifiers: keyboard::Modifiers,
) -> Option<CaptureAction> {
    use keyboard::{Key, Modifiers, key::Named};

    match key {
        Key::Character("s") if modifiers == Modifiers::COMMAND => Some(CaptureAction::Save),
        _ if tool == Tool::Text => None,
        Key::Named(Named::Enter) => Some(CaptureAction::Finish),
        Key::Character("z" | "Z") if modifiers == Modifiers::COMMAND | Modifiers::SHIFT => {
            Some(CaptureAction::Redo)
        }
        Key::Character("y") if modifiers == Modifiers::COMMAND => Some(CaptureAction::Redo),
        Key::Character("z") if modifiers == Modifiers::COMMAND => Some(CaptureAction::Undo),
        Key::Character("c") if modifiers == Modifiers::COMMAND => Some(CaptureAction::Copy),
        _ => None,
    }
}

fn corners(area: Rectangle) -> [Point; 4] {
    let x = area.x + area.width;
    let y = area.y + area.height;
    [
        area.position(),
        Point::new(x, area.y),
        Point::new(x, y),
        Point::new(area.x, y),
    ]
}

impl canvas::Program<CaptureAction> for Editor {
    type State = bool;

    fn update(
        &self,
        dragging: &mut bool,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<CaptureAction>> {
        use mouse::{Button, Event as Mouse};
        let fit = Fit::new(self.dimensions(), bounds.size());
        let message = match event {
            Event::Mouse(Mouse::ButtonPressed(Button::Right)) if cursor.is_over(bounds) => {
                CaptureAction::Cancel
            }
            Event::Mouse(Mouse::ButtonPressed(Button::Left)) => {
                let position = cursor.position_in(bounds)?;
                if !fit.bounds.contains(position) {
                    return None;
                }
                *dragging = self.tool != Tool::Text;
                let mut anchor = fit.point(position);
                let area = self.selection();
                if self.tool == Tool::Select && area.size() != self.dimensions() {
                    let handles = corners(area);
                    if let Some(i) = handles
                        .iter()
                        .position(|p| p.distance(anchor) * fit.scale <= 8.)
                    {
                        anchor = handles[(i + 2) % 4];
                    }
                }
                CaptureAction::Start(anchor)
            }
            Event::Mouse(Mouse::CursorMoved { position }) if *dragging => {
                CaptureAction::Move(fit.point(*position - Vector::new(bounds.x, bounds.y)))
            }
            Event::Mouse(Mouse::ButtonReleased(Button::Left)) if *dragging => {
                *dragging = false;
                CaptureAction::End
            }
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) if !*dragging => {
                shortcut(self.tool, key.as_ref(), *modifiers)?
            }
            _ => return None,
        };
        Some(canvas::Action::publish(message).and_capture())
    }

    fn draw(
        &self,
        _: &bool,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let image = self.dimensions();
        let fit = Fit::new(image, bounds.size());
        frame.translate(Vector::new(fit.bounds.x, fit.bounds.y));
        frame.scale(fit.scale);
        let area = self.selection();
        let right = area.x + area.width;
        let bottom = area.y + area.height;
        for (x, y, w, h) in [
            (0., 0., image.width, area.y),
            (0., bottom, image.width, image.height - bottom),
            (0., area.y, area.x, area.height),
            (right, area.y, image.width - right, area.height),
        ] {
            if w > 0. && h > 0. {
                frame.fill_rectangle(
                    Point::new(x, y),
                    Size::new(w, h),
                    Color::BLACK.scale_alpha(0.55),
                );
            }
        }
        let border = Stroke::default()
            .with_color(theme.palette().primary)
            .with_width(1.5 / fit.scale);
        frame.stroke_rectangle(area.position(), area.size(), border);
        if self.tool == Tool::Select && area.size() != image {
            let radius = 3.5 / fit.scale;
            for point in corners(area) {
                frame.fill_rectangle(
                    point - Vector::new(radius, radius),
                    Size::new(radius * 2., radius * 2.),
                    theme.palette().primary,
                );
            }
        }
        if let Some(drag) = &self.drag {
            if self.tool == Tool::Mosaic {
                let r = drag.area();
                frame.fill_rectangle(
                    Point::new(r.x, r.y),
                    Size::new(r.width, r.height),
                    Color::BLACK.scale_alpha(0.7),
                );
            } else if let Some(path) = drag.path(self.tool, self.brush().width()) {
                let point = |p: tiny_skia::Point| Point::new(p.x, p.y);
                let path = Path::new(|builder| {
                    for segment in path.segments() {
                        match segment {
                            PathSegment::MoveTo(a) => builder.move_to(point(a)),
                            PathSegment::LineTo(a) => builder.line_to(point(a)),
                            PathSegment::QuadTo(a, b) => {
                                builder.quadratic_curve_to(point(a), point(b))
                            }
                            PathSegment::CubicTo(a, b, c) => {
                                builder.bezier_curve_to(point(a), point(b), point(c))
                            }
                            PathSegment::Close => builder.close(),
                        }
                    }
                });
                frame.stroke(
                    &path,
                    Stroke::default()
                        .with_color(self.color)
                        .with_width(self.brush().width()),
                );
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _: &bool,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redo_accepts_both_bindings_and_text_keeps_its_shortcuts() {
        use keyboard::{Key::Character, Modifiers};

        let command = Modifiers::COMMAND;
        for (key, modifiers) in [("y", command), ("Z", command | Modifiers::SHIFT)] {
            assert!(matches!(
                shortcut(Tool::Select, Character(key), modifiers),
                Some(CaptureAction::Redo)
            ));
            assert!(shortcut(Tool::Text, Character(key), modifiers).is_none());
        }
        for key in ["z", "c"] {
            assert!(shortcut(Tool::Text, Character(key), command).is_none());
        }
        assert!(matches!(
            shortcut(Tool::Text, Character("s"), command),
            Some(CaptureAction::Save)
        ));
    }

    #[test]
    fn letterboxed_drag_clamps_to_source_pixels() {
        let fit = Fit::new(Size::new(1600., 800.), Size::new(800., 600.));
        assert_eq!(fit.point(Point::new(100., 140.)), Point::new(200., 80.));
        assert_eq!(fit.point(Point::new(-1., 30.)), Point::ORIGIN);
        assert_eq!(fit.point(Point::new(900., 610.)), Point::new(1600., 800.));
    }
}
