//! 让列表滚动到指定的行，或检查内容是否填满列表。
use super::*;
use iced::{
    Rectangle, Vector,
    advanced::widget::{
        self, Id, Operation,
        operation::{Outcome, Scrollable},
    },
};

struct Reveal {
    list: Id,
    row: Id,
    viewport: Rectangle,
    bounds: Option<Rectangle>,
}

pub(crate) fn reveal(room: i64) -> Task<Action> {
    scroll_to(ROOMS, Row::Room(room).id())
}

pub(super) fn scroll_to(list: &'static str, row: String) -> Task<Action> {
    widget::operate(Reveal {
        list: Id::new(list),
        row: row.into(),
        viewport: Rectangle::default(),
        bounds: None,
    })
}

impl Operation<Action> for Reveal {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Action>)) {
        visit(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        offset: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&self.list) {
            self.viewport = bounds + offset;
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.row) {
            self.bounds = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<Action> {
        let Some(bounds) = self.bounds else {
            return Outcome::None;
        };
        let top = bounds.y - self.viewport.y;
        let delta = top.min(0.) + (top + bounds.height - self.viewport.height).max(0.);
        if delta == 0. {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(widget::operation::scrollable::scroll_by(
            self.list.clone(),
            operation::AbsoluteOffset { x: 0., y: delta },
        )))
    }
}

/// 结果没有填满列表时滚动条不会出现，需要主动加载下一页。
struct Filled(bool);

pub(super) fn load_if_short() -> Task<Action> {
    widget::operate(Filled(true))
}

impl Operation<Action> for Filled {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Action>)) {
        visit(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new(RESULTS)) {
            self.0 = content.height > bounds.height;
        }
    }

    fn finish(&self) -> Outcome<Action> {
        if self.0 {
            Outcome::None
        } else {
            Outcome::Some(Action::Sidebar(SidebarAction::ScrolledToEnd(true)))
        }
    }
}
