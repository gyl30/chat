use super::*;
use iced::{border, widget::column};

const LIST: &str = "picker";
const SEARCH: &str = "picker-search";
const TITLE: &str = "picker-title";
const AVATAR: u16 = 48;
// Qt 的描边居中，Iced 的描边在边界内侧。
const CIRCLE_STROKE: f32 = 1.4;
const CIRCLE: f32 = 2. * 9.5 + CIRCLE_STROKE;
const CIRCLE_ROOM: f32 = 23.;

/// 选择好友：创建群聊，或邀请他们加入已有的群。
#[derive(Default)]
pub(crate) struct Picker {
    room: Option<i64>,
    title: String,
    query: String,
    chosen: BTreeSet<i64>,
    /// 已在群里的用户，不再列出。
    members: BTreeSet<i64>,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Title(String),
    Query(String),
    Toggle(i64),
    Submit,
    Created(Answer),
    Invited(Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Picker(event).into()
    }
}

fn row_id(user: &Value) -> String {
    format!("pick:{}", user["id"])
}

impl App {
    pub(super) fn open_picker(&mut self, room: Option<i64>) -> Result<Task<Action>, &'static str> {
        self.people.picker = Picker {
            room,
            members: room.map_or_else(BTreeSet::new, |_| self.room_member_ids()),
            ..Picker::default()
        };
        if room.is_some() && self.candidates().is_empty() {
            return Err("没有可邀请的好友");
        }
        Ok(operation::focus(if room.is_some() {
            SEARCH
        } else {
            TITLE
        }))
    }

    fn candidates(&self) -> Vec<&Value> {
        let state = &self.people.picker;
        let needle = needle(&state.query);
        let mut users: Vec<_> = items(&self.data.contacts["users"])
            .iter()
            .filter(|user| !state.members.contains(&number(&user["id"])))
            .filter(|user| needle.is_empty() || contains(user, &needle))
            .collect();
        users.sort_by(|a, b| natural_compare(name(a), name(b)));
        users
    }

    /// 选中之后又被删除的好友不再计入。
    fn chosen(&self) -> Vec<i64> {
        self.people
            .picker
            .chosen
            .iter()
            .copied()
            .filter(|user| self.is_friend(*user))
            .collect()
    }

    fn can_submit(&self) -> bool {
        let state = &self.people.picker;
        self.connected
            && !self.chosen().is_empty()
            && (state.room.is_some() || valid_title(&state.title))
    }

    pub(super) fn picker_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.candidates().into_iter().map(row_id).collect(),
        }
    }

    pub(super) fn picker_update(&mut self, event: Event) -> Task<Action> {
        let state = &mut self.people.picker;
        match event {
            Event::Title(title) => state.title = title,
            Event::Query(query) => {
                state.query = query;
                self.people.current = None;
            }
            Event::Toggle(user) => {
                if !state.chosen.remove(&user) {
                    state.chosen.insert(user);
                }
                let row = format!("pick:{user}");
                self.people.current = Some(row.clone());
                return operation::focus(row);
            }
            Event::Submit if self.can_submit() => {
                let members = self.chosen();
                self.pop_dialog();
                let state = &self.people.picker;
                return match state.room {
                    Some(room) => self.ask(
                        "invite_group_members",
                        json!({"conversation":room,"members":members}),
                        |result| PeopleAction::Picker(Event::Invited(result.map(drop))),
                    ),
                    None => {
                        let title = state.title.clone();
                        self.ask(
                            "create_group",
                            json!({"title":title,"members":members}),
                            |result| PeopleAction::Picker(Event::Created(result)),
                        )
                    }
                };
            }
            Event::Submit => {}
            Event::Created(Ok(group)) => return self.open(number(&group["conversation"]), None),
            Event::Invited(Ok(())) => return self.load_members(),
            Event::Created(Err(reason)) | Event::Invited(Err(reason)) => self.fail(reason),
        }
        Task::none()
    }

    pub(super) fn picker_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.picker;
        let sizes = kit.metrics();
        let side = f32::from(sizes.dialog.padding);
        let width = f32::from(sizes.dialog.medium_width);
        let invite = state.room.is_some();
        let mut top = column![]
            .spacing(f32::from(sizes.dialog.spacing))
            .padding([4., side]);
        if !invite {
            let title = kit
                .input("群名称", &state.title)
                .id(TITLE)
                .on_input(|title| Event::Title(title).into())
                .on_submit(Event::Submit.into());
            let gap = iced::Padding::ZERO.bottom(f32::from(sizes.group.create_top_gap));
            top = top.push(
                row![self.new_group_badge(), title]
                    .spacing(f32::from(sizes.group.create_identity_spacing))
                    .align_y(Center)
                    .padding(gap),
            );
        }
        top = top.push(kit.search("搜索好友", &state.query, |field| {
            field
                .id(SEARCH)
                .on_input(|query| Event::Query(query).into())
                .on_submit(Event::Submit.into())
        }));
        let count = self.chosen().len();
        let heading = row![
            kit.semibold(
                if invite {
                    "选择要邀请的好友"
                } else {
                    "选择成员"
                },
                Size::Meta
            )
            .color(rgb(kit.colors().text_secondary)),
            space::horizontal(),
        ]
        .push((count > 0).then(|| {
            kit.semibold(format!("已选 {count} 人"), Size::Meta)
                .color(rgb(kit.colors().accent))
        }))
        .padding(iced::Padding::from([0., side]).top(12).bottom(6));
        let users = self.candidates();
        let list: Ui<'_> = if users.is_empty() {
            let (icon, message) = if state.query.trim().is_empty() {
                (icon!("contacts"), "暂无可选好友")
            } else {
                (icon!("search"), "未找到好友")
            };
            kit.empty_state(Some(icon), message, "", Vec::new())
        } else {
            let rows = users
                .into_iter()
                .enumerate()
                .map(|(index, user)| self.picker_row(user, width - 2., index == 0));
            kit.scroll(column(rows))
                .id(LIST)
                .width(Fill)
                .height(Fill)
                .into()
        };
        let submit = kit
            .box_button(if invite { "邀请" } else { "创建群聊" }, Look::Plain)
            .on_press_maybe(self.can_submit().then_some(Event::Submit.into()));
        let cancel = kit.box_button("取消", Look::Plain).on_press(Action::Close);
        let buttons = row![space::horizontal(), submit, cancel]
            .spacing(6)
            .padding(iced::Padding::from([0., side]).top(16).bottom(side));
        let title = if invite {
            "邀请好友"
        } else {
            "创建群聊"
        };
        kit.dialog_box(
            column![kit.dialog_title(title, None), top, heading, list, buttons],
            width,
            self.list_height(),
        )
    }

    fn new_group_badge(&self) -> Ui<'static> {
        let kit = self.kit();
        let side = f32::from(kit.metrics().group.create_badge);
        let radius = kit.metrics().radius.group_badge;
        let fill = rgb(kit.colors().subtle);
        container(kit.glyph(icon!("groups"), 24, rgb(kit.colors().accent)))
            .center(side)
            .style(move |_| container::background(fill).border(border::rounded(radius)))
            .into()
    }

    fn picker_row<'a>(&'a self, user: &'a Value, width: f32, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let id = number(&user["id"]);
        let person = Person {
            avatar: self.list_avatar(name(user), id, AVATAR),
            avatar_size: AVATAR,
            on_avatar: None,
            trailing: Some((
                kit.pick_mark(self.people.picker.chosen.contains(&id)),
                CIRCLE_ROOM,
            )),
            height: kit.metrics().list.member_row_height,
            ..self.user_row(user, width)
        };
        let row = kit
            .person(person)
            .on_press(Event::Toggle(id).into())
            .on_enter(Event::Submit.into());
        let current = self.people.current.as_ref();
        let id = row_id(user);
        let row = if current == Some(&id) || (first && current.is_none()) {
            row
        } else {
            row.skip_focus()
        };
        row.id(id).on_key(super::rows::list_key).into()
    }
}

impl crate::kit::Kit {
    /// 多选列表右侧的圆形勾选标记。
    fn pick_mark(self, chosen: bool) -> Ui<'static> {
        let c = self.colors();
        let mark: Ui<'_> = if chosen {
            self.glyph(icon!("check"), 14, rgb(c.on_accent)).into()
        } else {
            space::horizontal().width(0).into()
        };
        let circle = container(mark).center(CIRCLE).style(move |_| {
            let (surface, line) = if chosen {
                (container::background(rgb(c.accent)), c.accent)
            } else {
                (container::Style::default(), c.text_muted)
            };
            surface.border(
                border::rounded(CIRCLE / 2.)
                    .width(CIRCLE_STROKE)
                    .color(rgb(line)),
            )
        });
        container(circle).center_x(CIRCLE_ROOM).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creating_needs_a_title_and_a_current_friend() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data.contacts = json!({"users":[{"id":2,"username":"bob"}]});
        let _ = app.open_picker(None);
        let _ = app.picker_update(Event::Toggle(2));
        assert!(!app.can_submit());
        let _ = app.picker_update(Event::Title(" ".into()));
        assert!(!app.can_submit());
        let _ = app.picker_update(Event::Title("周末".into()));
        assert!(app.can_submit());
        app.data.contacts = json!({"users":[]});
        assert!(!app.can_submit());
    }

    #[test]
    fn members_are_not_offered_again() {
        let mut app = App::default();
        app.data.contacts = json!({"users":[{"id":2,"username":"bob"},{"id":3,"username":"li"}]});
        app.people.picker.members = BTreeSet::from([2]);
        let ids: Vec<_> = app
            .candidates()
            .iter()
            .map(|user| number(&user["id"]))
            .collect();
        assert_eq!(ids, [3]);
    }
}
