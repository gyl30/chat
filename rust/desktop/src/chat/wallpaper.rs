use crate::{Action, appearance::rgb};
use iced::{
    Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::{
        canvas::{self, Frame, Geometry, gradient},
        image::Handle,
    },
};

pub(crate) struct Backdrop(pub chat_theme::Pattern<Handle>);

impl canvas::Program<Action> for Backdrop {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let [start, end] = self.0.gradient.map(rgb);
        let gradient =
            gradient::Linear::new(Point::ORIGIN, Point::new(bounds.width, bounds.height))
                .add_stop(0., start)
                .add_stop(1., end);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), gradient);
        let size = Size::new(self.0.size, self.0.size);
        for (x, y) in self.0.origins(bounds.width, bounds.height) {
            frame.draw_image(Rectangle::new(Point::new(x, y), size), &self.0.image);
        }
        vec![frame.into_geometry()]
    }
}
