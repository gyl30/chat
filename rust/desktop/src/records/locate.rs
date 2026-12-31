//! 把滚动区里的某个容器带到可见范围。
use super::*;
use iced::{
    Rectangle, Vector,
    advanced::widget::{
        Id, Operation, operate,
        operation::{Outcome, Scrollable, scrollable},
    },
};

struct Reveal {
    area: Id,
    target: Id,
    /// 对齐到顶端，否则只移动必要的距离。
    align: bool,
    view: Rectangle,
    found: Option<Rectangle>,
}

pub(super) fn reveal(area: &'static str, target: impl Into<Id>) -> Task<Action> {
    locate(area, target, false)
}

pub(super) fn align(area: &'static str, target: impl Into<Id>) -> Task<Action> {
    locate(area, target, true)
}

fn locate(area: &'static str, target: impl Into<Id>, align: bool) -> Task<Action> {
    operate(Reveal {
        area: Id::new(area),
        target: target.into(),
        align,
        view: Rectangle::default(),
        found: None,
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
        if id == Some(&self.area) {
            self.view = bounds + offset;
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.target) {
            self.found = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<Action> {
        let Some(found) = self.found else {
            return Outcome::None;
        };
        let above = found.y - self.view.y;
        let below = above + found.height - self.view.height;
        let distance = if self.align || above < 0. {
            above
        } else {
            below.max(0.)
        };
        if distance == 0. {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(scrollable::scroll_by(
            self.area.clone(),
            operation::AbsoluteOffset { x: 0., y: distance },
        )))
    }
}
