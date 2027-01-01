use super::{profile::Relation, *};
use iced::widget::column;

const LIST: &str = "found-users";
const SEARCH: &str = "found-users-search";

#[derive(Default)]
pub(crate) struct AddFriend {
    above: std::cell::Cell<f32>,
    query: String,
    turn: u64,
    /// 正在查找的内容，查找结束后为 None。
    searching: Option<String>,
    /// 上一次查找的内容和结果。
    answer: Option<(String, Result<Vec<Value>, String>)>,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Query(String),
    Search,
    Found(u64, Answer),
    Sent(i64, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::AddFriend(event).into()
    }
}

/// 用户名完全相同的排在最前面，其余按名称排序。
fn sort(users: &mut [Value], query: &str) {
    let exact = |user: &Value| !string(&user["username"]).eq_ignore_ascii_case(query);
    users.sort_by(|a, b| {
        exact(a)
            .cmp(&exact(b))
            .then_with(|| natural_compare(name(a), name(b)))
    });
}

impl AddFriend {
    fn found(&self) -> &[Value] {
        match &self.answer {
            Some((_, Ok(users))) => users,
            _ => &[],
        }
    }

    fn receive(&mut self, turn: u64, result: Answer) -> bool {
        if turn != self.turn {
            return false;
        }
        let Some(query) = self.searching.take() else {
            return false;
        };
        let users = result.map(|result| {
            let mut users = items(&result["users"]).to_vec();
            sort(&mut users, &query);
            users
        });
        self.answer = Some((query, users));
        true
    }
}

fn row_id(user: &Value) -> String {
    format!("found:{}", user["id"])
}

impl App {
    pub(super) fn open_add_friend(&mut self) -> Task<Action> {
        self.people.add_friend = AddFriend::default();
        operation::focus(SEARCH)
    }

    pub(super) fn found_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.people.add_friend.found().iter().map(row_id).collect(),
        }
    }

    pub(super) fn add_friend_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Query(query) => {
                if query.trim().is_empty() {
                    self.people.add_friend = AddFriend::default();
                    self.people.current = None;
                }
                self.people.add_friend.query = query;
            }
            Event::Search => {
                let query = self.people.add_friend.query.trim().to_owned();
                if query.is_empty() || !self.connected {
                    return Task::none();
                }
                let turn = self.people.next_turn();
                self.people.current = None;
                self.people.add_friend.turn = turn;
                self.people.add_friend.searching = Some(query.clone());
                return self.ask("search_users", json!({"query":query}), move |result| {
                    PeopleAction::AddFriend(Event::Found(turn, result))
                });
            }
            Event::Found(turn, result) => {
                if !self.people.add_friend.receive(turn, result) {
                    return Task::none();
                }
                let users = self.people.add_friend.found().to_vec();
                return Task::batch([
                    self.observe_avatars(&users),
                    super::rows::reset_scroll(LIST, &self.people.add_friend.above),
                ]);
            }
            Event::Sent(user, result) => return self.friend_requested(user, result),
        }
        Task::none()
    }

    pub(super) fn add_friend_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.add_friend;
        let search = kit.search(
            "用户名或昵称，按回车查找",
            &state.query,
            |field| {
                let field = field.id(SEARCH);
                if self.connected {
                    field
                        .on_input(|query| Event::Query(query).into())
                        .on_submit(Event::Search.into())
                } else {
                    field
                }
            },
        );
        let side = f32::from(kit.metrics().dialog.padding);
        let intro = |icon: Glyph, text: String, hint: &'static str, error| {
            let gap =
                iced::Padding::ZERO.bottom(f32::from(kit.metrics().profile.add_contact_margins[3]));
            container(kit.intro(icon, text, hint, error))
                .padding(gap.horizontal(side))
                .center_y(Fill)
                .into()
        };
        let content: Ui<'_> = if !self.connected {
            intro(
                icon!("user-plus"),
                "当前离线".into(),
                "恢复连接后即可查找用户",
                false,
            )
        } else if state.searching.is_some() && state.found().is_empty() {
            container(kit.loading("正在搜索…")).center(Fill).into()
        } else {
            match &state.answer {
                None => intro(
                    icon!("user-plus"),
                    "查找想添加的人".into(),
                    "输入对方的用户名或昵称后按回车查找，找到后点击查看资料并添加",
                    false,
                ),
                Some((_, Err(reason))) => intro(icon!("search"), reason.clone(), "", true),
                Some((query, Ok(users))) if users.is_empty() => intro(
                    icon!("search"),
                    format!("没有找到“{query}”"),
                    "检查拼写，或换成对方的用户名试试",
                    false,
                ),
                Some((_, Ok(users))) => {
                    let list = column(
                        users
                            .iter()
                            .enumerate()
                            .map(|(index, user)| self.found_row(user, index == 0)),
                    );
                    kit.scroll(list)
                        .id(LIST)
                        .remember_y(&self.people.add_friend.above)
                        .height(Fill)
                        .into()
                }
            }
        };
        kit.list_dialog(
            "添加好友",
            self.list_height(),
            column![
                container(search).padding(iced::Padding::from([0., side]).top(4).bottom(8)),
                content
            ],
            Vec::new(),
        )
    }

    fn found_row<'a>(&'a self, user: &'a Value, first: bool) -> Ui<'a> {
        let id = number(&user["id"]);
        let about = match self.relation(id) {
            Relation::Own => "这是你",
            Relation::Friend => "已是好友",
            Relation::Incoming => "对方向你发送了好友申请",
            Relation::Outgoing => "已发出申请，等待对方同意",
            Relation::Stranger => "",
        };
        let kit = self.kit();
        let person = Person {
            about: about.into(),
            about_color: kit.colors().text_secondary,
            online: false,
            ..self.user_row(user, self.list_width())
        };
        let row = kit.person(person).on_press(Action::Show(Dialog::User(id)));
        self.list_row(row, row_id(user), first).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exact_username_is_listed_first() {
        let mut users = vec![
            json!({"id":1,"username":"adam"}),
            json!({"id":2,"username":"zoe","nickname":"Ann"}),
            json!({"id":3,"username":"Zo"}),
        ];
        sort(&mut users, "zo");
        let order: Vec<_> = users.iter().map(|user| number(&user["id"])).collect();
        assert_eq!(order, [3, 1, 2]);
    }

    #[test]
    fn an_older_search_cannot_replace_the_current_one() {
        let mut state = AddFriend {
            turn: 2,
            searching: Some("bob".into()),
            ..AddFriend::default()
        };
        let found = json!({"users":[{"id":1,"username":"alice"}]});
        assert!(!state.receive(1, Ok(found.clone())));
        assert!(state.answer.is_none() && state.searching.is_some());
        assert!(state.receive(2, Ok(found)));
        assert_eq!(state.found().len(), 1);
        assert!(state.searching.is_none());
    }
}
