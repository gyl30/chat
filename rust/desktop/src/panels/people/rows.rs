use super::*;
use crate::sidebar::Step;
use iced::{
    Rectangle, Vector,
    advanced::widget::{Id, Operation, operation::Outcome, operation::Scrollable},
    keyboard::key::Named,
};
use std::collections::HashSet;

/// 可以用方向键移动的列表。
pub(crate) struct Rows {
    pub scroll: &'static str,
    /// 列表上方的搜索框，没有时为空。
    pub search: &'static str,
    pub ids: Vec<String>,
}

enum Target<'a> {
    Search,
    Row(&'a String),
    /// 翻页的目标由各行的位置决定，参数为当前行号和是否向上。
    Page(usize, bool),
    Stay,
}

/// 按键之后的当前行。第一行再向上回到搜索框。
fn step<'a>(ids: &'a [String], current: Option<&str>, step: Step) -> Target<'a> {
    let row = |id: Option<&'a String>| id.map_or(Target::Stay, Target::Row);
    let at = current.and_then(|id| ids.iter().position(|row| row == id));
    match (at, step) {
        (_, Step::First) | (None, Step::Down) => row(ids.first()),
        (_, Step::Last) => row(ids.last()),
        (None | Some(0), Step::Up) => Target::Search,
        (Some(at), Step::Up) => row(ids.get(at - 1)),
        (Some(at), Step::Down) => row(ids.get(at + 1).or(ids.last())),
        (Some(at), Step::PageUp) => Target::Page(at, true),
        (Some(at), Step::PageDown) => Target::Page(at, false),
        (None, Step::PageUp | Step::PageDown) => Target::Stay,
    }
}

/// QListView 从当前行靠近翻页方向反面的边缘算起，选择整页中最后完整显示的行。
fn page(rows: &[Rectangle], at: usize, height: f32, up: bool) -> Option<usize> {
    let row = rows.get(at)?;
    if up {
        let top = row.y + row.height - height;
        Some(
            rows[..at]
                .iter()
                .position(|other| other.y >= top)
                .unwrap_or(at),
        )
    } else {
        let bottom = row.y + height;
        Some(
            at + rows[at..]
                .iter()
                .rposition(|other| other.y + other.height <= bottom)
                .unwrap_or(0),
        )
    }
}

pub(super) fn list_key(key: Named) -> Option<Action> {
    let step = match key {
        Named::Home => Step::First,
        Named::End => Step::Last,
        Named::PageUp => Step::PageUp,
        Named::PageDown => Step::PageDown,
        _ => return None,
    };
    Some(PeopleAction::Step(step).into())
}

/// 找出列表的可见范围和各行的位置，再由 `then` 决定下一步。
struct Measure<F> {
    list: Id,
    ids: HashSet<Id>,
    view: Rectangle,
    rows: Vec<Rectangle>,
    then: F,
}

impl<F: Fn(Rectangle, &[Rectangle]) -> Outcome<Action> + Send> Operation<Action> for Measure<F> {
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
        if id.is_some_and(|id| self.ids.contains(id)) {
            self.rows.push(bounds);
        }
    }

    fn finish(&self) -> Outcome<Action> {
        (self.then)(self.view, &self.rows)
    }
}

fn measure(
    list: &'static str,
    ids: &[String],
    then: impl Fn(Rectangle, &[Rectangle]) -> Outcome<Action> + Send + 'static,
) -> Task<Action> {
    iced::advanced::widget::operate(Measure {
        list: list.into(),
        ids: ids.iter().map(|id| id.clone().into()).collect(),
        view: Rectangle::default(),
        rows: Vec::new(),
        then,
    })
}

/// 搜索后既要移动现有的滚动区，也要清除稍后重建时恢复的位置。
pub(super) fn reset_scroll(list: &'static str, above: &std::cell::Cell<f32>) -> Task<Action> {
    above.set(0.);
    operation::scroll_to(list, operation::AbsoluteOffset { x: 0., y: 0. })
}

/// 把一行滚动到列表的可见范围内。
fn reveal(list: &'static str, row: &str) -> Task<Action> {
    measure(list, &[row.to_owned()], move |view, rows| {
        let Some(row) = rows.first() else {
            return Outcome::None;
        };
        let top = row.y - view.y;
        let y = top.min(0.) + (top + row.height - view.height).max(0.);
        if y == 0. {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(
            iced::advanced::widget::operation::scrollable::scroll_by(
                list.into(),
                operation::AbsoluteOffset { x: 0., y },
            ),
        ))
    })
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

    pub(super) fn move_row(&mut self, by: Step) -> Task<Action> {
        let Some(rows) = self.rows() else {
            return Task::none();
        };
        match step(&rows.ids, self.people.current.as_deref(), by) {
            Target::Row(id) => self.enter_row(id.clone()),
            Target::Search if !rows.search.is_empty() => {
                self.people.current = None;
                operation::focus(rows.search)
            }
            Target::Page(at, up) => {
                let ids = rows.ids.clone();
                measure(rows.scroll, &rows.ids, move |view, rows| {
                    page(rows, at, view.height, up)
                        .and_then(|row| ids.get(row))
                        .map_or(Outcome::None, |id| {
                            Outcome::Some(PeopleAction::Enter(id.clone()).into())
                        })
                })
            }
            Target::Search | Target::Stay => Task::none(),
        }
    }

    /// 让一行成为当前行，取得焦点并滚动到可见范围内。
    pub(super) fn enter_row(&mut self, id: String) -> Task<Action> {
        let Some(rows) = self.rows() else {
            return Task::none();
        };
        if !rows.ids.contains(&id) {
            return Task::none();
        }
        self.people.current = Some(id.clone());
        if self.dialog() == Some(&Dialog::Channels) {
            self.select_current_channel();
        } else if self.dialog() == Some(&Dialog::Bots) {
            self.select_current_bot();
        }
        let shown = reveal(rows.scroll, &id);
        operation::focus(id).chain(shown)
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
        row.id(id).on_key(list_key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(ids: &[String], current: Option<&str>, by: Step) -> String {
        match step(ids, current, by) {
            Target::Search => "search".into(),
            Target::Row(id) => id.clone(),
            Target::Page(at, up) => format!("page {at} {up}"),
            Target::Stay => String::new(),
        }
    }

    #[test]
    fn keys_start_at_the_first_row_and_return_to_the_search_field() {
        let ids = ["a", "b", "c"].map(String::from);
        for (current, by, expected) in [
            (None, Step::Down, "a"),
            (Some("a"), Step::Down, "b"),
            (Some("c"), Step::Down, "c"),
            (Some("b"), Step::Up, "a"),
            (Some("a"), Step::Up, "search"),
            (None, Step::Up, "search"),
            (Some("filtered"), Step::Down, "a"),
            (Some("c"), Step::First, "a"),
            (Some("a"), Step::Last, "c"),
            (Some("b"), Step::PageDown, "page 1 false"),
        ] {
            assert_eq!(moved(&ids, current, by), expected);
        }
        assert_eq!(moved(&[], None, Step::Down), "");
        assert_eq!(moved(&[], None, Step::Last), "");
    }

    #[test]
    fn a_page_moves_by_the_visible_height() {
        let mut rows = Vec::new();
        let mut y = 100.;
        for height in [38., 56., 56., 38., 56., 56., 56., 56.] {
            rows.push(Rectangle::new(
                iced::Point::new(0., y),
                iced::Size::new(400., height),
            ));
            y += height;
        }
        for (height, down, up) in [
            (100., [1, 1, 3, 4, 4, 5, 6, 7], [0, 0, 2, 2, 3, 5, 6, 7]),
            (149., [1, 2, 3, 4, 5, 6, 7, 7], [0, 0, 1, 2, 3, 4, 5, 6]),
            (150., [2, 3, 4, 5, 5, 6, 7, 7], [0, 0, 0, 1, 2, 3, 5, 6]),
            (200., [3, 3, 4, 5, 6, 7, 7, 7], [0, 0, 0, 0, 2, 3, 4, 5]),
        ] {
            for at in 0..rows.len() {
                assert_eq!(page(&rows, at, height, false), Some(down[at]));
                assert_eq!(page(&rows, at, height, true), Some(up[at]));
            }
        }
        assert_eq!(page(&rows, 8, 150., true), None);
    }

    #[tokio::test]
    async fn only_the_current_row_handles_keyboard_actions_after_focus_moves() {
        use iced::{
            Event, Font, Pixels, Renderer,
            advanced::{clipboard, mouse, renderer::Headless, widget::operation::focusable},
            keyboard::{self, Key, key},
            widget::{column, space},
        };
        use iced_runtime::{UserInterface, user_interface::Cache};

        let mut app = App::default();
        let mut renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.), None)
            .await
            .unwrap();
        let mut cache = Cache::new();
        let keys = [Named::Enter, Named::Space, Named::ContextMenu].map(|key| {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(key),
                modified_key: Key::Named(key),
                physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            })
        });
        // 复用同一棵控件树，覆盖逐行下移、跳到末行和回到首行。
        for current in [1, 2, 10, 1] {
            let id = format!("row-{current}");
            app.pick_row(Some(id.clone()));
            let rows = (1..=10).map(|n| {
                let row = press(space::horizontal())
                    .height(30)
                    .on_press(Action::ToggleSelection(n))
                    .on_enter(Action::Open(n, None))
                    .on_context(move |_| Action::Context(n));
                Ui::from(app.list_row(row, format!("row-{n}"), n == 1))
            });
            let mut ui = UserInterface::build(
                column(rows),
                iced::Size::new(320., 320.),
                cache,
                &mut renderer,
            );
            ui.operate(&renderer, &mut focusable::focus(id.into()));
            let mut messages = Vec::new();
            let _ = ui.update(
                &keys,
                mouse::Cursor::Unavailable,
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            assert!(matches!(
                messages.as_slice(),
                [Action::Open(a, None), Action::ToggleSelection(b), Action::Context(c)]
                    if [*a, *b, *c] == [current; 3]
            ));
            cache = ui.into_cache();
        }
    }
}
