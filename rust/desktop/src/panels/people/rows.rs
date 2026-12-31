use super::*;
use iced::{
    Rectangle, Vector,
    advanced::widget::{Id, Operation, operation::Outcome, operation::Scrollable},
};

/// 可以用方向键移动的列表。
pub(crate) struct Rows {
    pub scroll: &'static str,
    /// 列表上方的搜索框，没有时为空。
    pub search: &'static str,
    pub ids: Vec<String>,
}

/// 按方向键之后的当前行，None 表示回到搜索框。
fn step<'a>(ids: &'a [String], current: Option<&str>, up: bool) -> Option<&'a String> {
    let at = current.and_then(|id| ids.iter().position(|row| row == id));
    match (at, up) {
        (None, true) | (Some(0), true) => None,
        (None, false) => ids.first(),
        (Some(at), true) => ids.get(at - 1),
        (Some(at), false) => ids.get(at + 1).or(ids.last()),
    }
}

/// 把一行滚动到列表的可见范围内。
struct Reveal {
    list: Id,
    row: Id,
    view: Rectangle,
    bounds: Option<Rectangle>,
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
            self.view = bounds + offset;
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.row) {
            self.bounds = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<Action> {
        let Some(row) = self.bounds else {
            return Outcome::None;
        };
        let top = row.y - self.view.y;
        let y = top.min(0.) + (top + row.height - self.view.height).max(0.);
        if y == 0. {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(
            iced::advanced::widget::operation::scrollable::scroll_by(
                self.list.clone(),
                operation::AbsoluteOffset { x: 0., y },
            ),
        ))
    }
}

impl App {
    fn rows(&self) -> Option<Rows> {
        match self.dialog()? {
            Dialog::Friends => Some(self.friend_rows()),
            Dialog::AddFriend => Some(self.found_rows()),
            Dialog::Groups => Some(self.group_rows()),
            Dialog::CreateGroup | Dialog::Invite(_) => Some(self.picker_rows()),
            Dialog::Channels => Some(self.channel_rows()),
            Dialog::Bookmarks => Some(self.bookmark_rows()),
            Dialog::Forward(_) => Some(self.forward_rows()),
            Dialog::Shared(..) => Some(self.shared_rows()),
            Dialog::Room(room)
                if *room == self.people.room.id
                    && self.people.room.page == super::room::Page::Overview =>
            {
                Some(self.member_rows())
            }
            _ => self.account_rows(),
        }
    }

    pub(crate) fn picked_row(&self) -> Option<&str> {
        self.people.current.as_deref()
    }

    pub(crate) fn pick_row(&mut self, row: Option<String>) {
        self.people.current = row;
    }

    pub(super) fn move_row(&mut self, up: bool) -> Task<Action> {
        let Some(rows) = self.rows() else {
            return Task::none();
        };
        let next = step(&rows.ids, self.people.current.as_deref(), up).cloned();
        if next.is_none() && rows.search.is_empty() {
            return Task::none();
        }
        self.people.current.clone_from(&next);
        if self.dialog() == Some(&Dialog::Channels) {
            self.select_current_channel();
        }
        match next {
            Some(row) => {
                operation::focus(row.clone()).chain(iced::advanced::widget::operate(Reveal {
                    list: rows.scroll.into(),
                    row: row.into(),
                    view: Rectangle::default(),
                    bounds: None,
                }))
            }
            None => operation::focus(rows.search),
        }
    }

    /// 给列表行加上 id 和当前行外观。Tab 只停在当前行，没有当前行时停在第一行。
    pub(crate) fn list_row<'a>(&self, row: Press<'a>, id: String, first: bool) -> Press<'a> {
        let current = self.people.current.as_ref();
        let selected = current == Some(&id);
        let panel = rgb(self.skin().colors.panel);
        let paint = self.kit().list_row(selected);
        let row = row.paint(move |status, focused| {
            let mut face = paint(status, focused);
            face.text = Some(match face.background {
                Some(iced::Background::Color(fill)) => fill,
                _ => panel,
            });
            face
        });
        let row = if selected || (first && current.is_none()) {
            row
        } else {
            row.skip_focus()
        };
        row.id(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_start_at_the_first_row_and_return_to_the_search_field() {
        let ids = ["a", "b"].map(String::from);
        assert_eq!(step(&ids, None, false), Some(&ids[0]));
        assert_eq!(step(&ids, Some("a"), false), Some(&ids[1]));
        assert_eq!(step(&ids, Some("b"), false), Some(&ids[1]));
        assert_eq!(step(&ids, Some("b"), true), Some(&ids[0]));
        assert_eq!(step(&ids, Some("a"), true), None);
        assert_eq!(step(&ids, None, true), None);
        assert_eq!(step(&ids, Some("filtered"), false), Some(&ids[0]));
        assert_eq!(step(&[], None, false), None);
    }
}
