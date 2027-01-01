use super::*;
use chat_ui_media::preferences::folder_file;
use iced::widget::column;

const LIST: &str = "friends";
const SEARCH: &str = "friends-search";
const DEFAULT_GROUP: &str = "我的好友";
const MAX_LABEL: usize = 32;

#[derive(Default)]
pub(crate) struct Friends {
    above: std::cell::Cell<f32>,
    query: String,
    collapsed: BTreeSet<String>,
    pub(super) dragging: Option<i64>,
    /// 正在重命名的分组，新建时为空。
    editing: String,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Query(String),
    OpenFirst,
    Toggle(String),
    Menu(i64, Spot),
    GroupMenu(String, Spot),
    Move(i64, String),
    AskRemark(i64),
    Remark(i64, String),
    AskGroup(String),
    SaveGroup(String),
    DeleteGroup(String),
    Remove(i64),
    Removed(Result<(), String>),
    Drag(i64),
    Drop(String),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Friends(event).into()
    }
}

#[derive(Debug, PartialEq)]
enum Row<'a> {
    Header {
        group: &'a str,
        count: usize,
        open: bool,
    },
    Friend(&'a Value),
}

impl Row<'_> {
    fn id(&self) -> String {
        match self {
            Self::Header { group, .. } => format!("friend-group:{group}"),
            Self::Friend(user) => format!("friend:{}", user["id"]),
        }
    }
}

/// 未分组的好友在最前面，没有标题；搜索时忽略折叠状态并隐藏空分组。
fn list<'a>(contacts: &'a Value, query: &str, collapsed: &BTreeSet<String>) -> Vec<Row<'a>> {
    let needle = needle(query);
    let mut users: Vec<_> = items(&contacts["users"])
        .iter()
        .filter(|user| needle.is_empty() || contains(user, &needle))
        .collect();
    users.sort_by(|a, b| natural_compare(name(a), name(b)));
    let mut groups: Vec<_> = items(&contacts["groups"])
        .iter()
        .map(string)
        .filter(|group| !group.is_empty())
        .collect();
    groups.sort_by(|a, b| natural_compare(a, b));
    let mut rows: Vec<_> = users
        .iter()
        .filter(|user| !groups.contains(&string(&user["group"])))
        .map(|user| Row::Friend(user))
        .collect();
    if items(&contacts["users"]).is_empty() {
        return rows;
    }
    for group in groups {
        let members = users.iter().filter(|user| user["group"] == group);
        let count = members.clone().count();
        if count == 0 && !needle.is_empty() {
            continue;
        }
        let open = !needle.is_empty() || !collapsed.contains(group);
        rows.push(Row::Header { group, count, open });
        if open {
            rows.extend(members.map(|user| Row::Friend(user)));
        }
    }
    rows
}

impl App {
    fn collapsed_file(&self) -> String {
        format!("friend-{}", folder_file(&self.account.server, self.user))
    }

    fn friends(&self) -> Vec<Row<'_>> {
        let state = &self.people.friends;
        list(&self.data.contacts, &state.query, &state.collapsed)
    }

    pub(super) fn friend_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.friends().iter().map(Row::id).collect(),
        }
    }

    pub(super) fn open_friends(&mut self) -> Task<Action> {
        self.people.friends = Friends {
            collapsed: preferences::load(&self.collapsed_file()).unwrap_or_default(),
            ..Friends::default()
        };
        if self.connected {
            self.reload_contacts();
        }
        operation::focus(SEARCH)
    }

    pub(super) fn friends_update(&mut self, event: Event) -> Task<Action> {
        let groups = items(&self.data.contacts["groups"]);
        match event {
            Event::Query(query) => {
                self.people.friends.query = query;
                self.people.current = None;
                return super::rows::reset_scroll(LIST, &self.people.friends.above);
            }
            Event::OpenFirst => {
                let first = self.friends().into_iter().find_map(|row| match row {
                    Row::Friend(user) => user["id"].as_i64(),
                    Row::Header { .. } => None,
                });
                if let Some(user) = first
                    && self.connected
                {
                    return self.chat_with(user);
                }
            }
            Event::Toggle(group) => {
                let collapsed = &mut self.people.friends.collapsed;
                collapsed.retain(|name| groups.iter().any(|group| group == name));
                if !collapsed.remove(&group) {
                    collapsed.insert(group);
                }
                if let Err(error) =
                    preferences::save(&self.collapsed_file(), &self.people.friends.collapsed)
                {
                    self.fail(format!("无法保存分组状态：{error}"));
                }
            }
            Event::Menu(user, spot) if self.connected => {
                self.people.current = Some(format!("friend:{user}"));
                return self.handle(Popup::at_cursor(spot, self.friend_menu(user)));
            }
            Event::GroupMenu(group, spot) if self.connected => {
                let mut entries = vec![Entry::plain(
                    "新建分组",
                    Event::AskGroup(String::new()).into(),
                )];
                if !group.is_empty() {
                    self.people.current = Some(format!("friend-group:{group}"));
                    entries.push(Entry::plain(
                        "重命名分组",
                        Event::AskGroup(group.clone()).into(),
                    ));
                    entries.push(Entry::plain(
                        "删除分组",
                        Action::Ask(Confirm::new(
                            "删除分组",
                            "该组好友将移出分组。",
                            "删除",
                            Event::DeleteGroup(group).into(),
                        )),
                    ));
                }
                return self.handle(Popup::at_cursor(spot, entries));
            }
            Event::Menu(..) | Event::GroupMenu(..) => {}
            Event::Move(user, group) => {
                return self.change_contacts("move_friend", json!({"user":user,"group":group}));
            }
            Event::AskRemark(user) => {
                let remark = &find(items(&self.data.contacts["users"]), user)["remark"];
                return self.show(Dialog::Prompt(Prompt {
                    title: "编辑备注".into(),
                    label: "备注（最多 32 个字符，留空恢复用户名）".into(),
                    value: string(remark).into(),
                    then: |user, remark| Event::Remark(user, remark).into(),
                    subject: user,
                }));
            }
            Event::Remark(_, remark) if remark.chars().count() > MAX_LABEL => {
                self.fail("好友备注最多 32 个字符");
            }
            Event::Remark(user, remark) => {
                return self
                    .change_contacts("set_friend_remark", json!({"user":user,"remark":remark}));
            }
            Event::AskGroup(group) => {
                self.people.friends.editing.clone_from(&group);
                return self.show(Dialog::Prompt(Prompt {
                    title: if group.is_empty() {
                        "新建分组"
                    } else {
                        "重命名分组"
                    }
                    .into(),
                    label: "分组名称（最多 32 个字符）".into(),
                    value: group,
                    then: |_, name| Event::SaveGroup(name).into(),
                    subject: 0,
                }));
            }
            Event::SaveGroup(name) => {
                let name = name.trim();
                if !(1..=MAX_LABEL).contains(&name.chars().count()) || name == DEFAULT_GROUP {
                    self.fail("请输入 1–32 个字符的自定义分组名称");
                    return Task::none();
                }
                let old = std::mem::take(&mut self.people.friends.editing);
                return if old.is_empty() {
                    self.change_contacts("create_friend_group", json!({"name":name}))
                } else {
                    self.change_contacts("rename_friend_group", json!({"group":old,"name":name}))
                };
            }
            Event::DeleteGroup(group) => {
                return self.change_contacts("delete_friend_group", json!({"group":group}));
            }
            Event::Remove(user) => {
                self.remove_dialog(&Dialog::User(user));
                return self.ask("remove_contact", json!({"user":user}), |result| {
                    PeopleAction::Friends(Event::Removed(result.map(drop)))
                });
            }
            Event::Removed(Ok(())) => self.reload_contacts(),
            Event::Removed(Err(reason)) => self.fail(format!("删除好友失败：{reason}")),
            Event::Drag(user) if self.connected => {
                self.people.current = Some(format!("friend:{user}"));
                self.people.friends.dragging = Some(user);
            }
            Event::Drag(_) => {}
            Event::Drop(group) => {
                let moves = self.moves_to(&group);
                if let Some(user) = self.people.friends.dragging.take()
                    && moves
                {
                    return self.change_contacts("move_friend", json!({"user":user,"group":group}));
                }
            }
        }
        Task::none()
    }

    /// 正在拖动的好友放到这个分组后会不会换组。
    fn moves_to(&self, group: &str) -> bool {
        self.connected
            && self.people.friends.dragging.is_some_and(|user| {
                let contact = find(items(&self.data.contacts["users"]), user);
                !contact.is_null() && string(&contact["group"]) != group
            })
    }

    /// 列表行同时是拖放的目标，松开后好友移到该行所在的分组。
    fn drop_target<'a>(&self, row: Press<'a>, group: &str) -> Ui<'a> {
        let row = if self.moves_to(group) {
            row.outline_hovered(rgb(self.kit().colors().text))
        } else {
            row
        };
        mouse_area(row)
            .on_release(Event::Drop(group.into()).into())
            .into()
    }

    fn friend_menu(&self, id: i64) -> Vec<Entry> {
        let user = find(items(&self.data.contacts["users"]), id);
        let group = string(&user["group"]);
        let groups: Vec<_> = items(&self.data.contacts["groups"])
            .iter()
            .map(string)
            .filter(|name| !name.is_empty())
            .map(|name| {
                Entry::plain(name, Event::Move(id, name.into()).into()).enabled(name != group)
            })
            .collect();
        let mut entries = vec![
            Entry::new(icon!("chat"), "发消息", PeopleAction::Chat(id).into()),
            Entry::new(
                icon!("contacts"),
                "查看资料",
                Action::Show(Dialog::User(id)),
            ),
            Entry::separator(),
            Entry::plain("编辑备注", Event::AskRemark(id).into()),
        ];
        if !groups.is_empty() {
            entries.push(Entry::submenu("移动到分组", groups));
        }
        if !group.is_empty() {
            entries.push(Entry::plain(
                "移出分组",
                Event::Move(id, String::new()).into(),
            ));
        }
        entries.push(Entry::separator());
        entries.push(
            Entry::new(
                icon!("user-minus"),
                "删除好友",
                Action::Ask(remove_friend(id, name(user))),
            )
            .danger(),
        );
        entries
    }

    pub(super) fn friends_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let query = &self.people.friends.query;
        let search = kit.search("搜索好友", query, |field| {
            field
                .id(SEARCH)
                .on_input(|query| Event::Query(query).into())
                .on_submit(Event::OpenFirst.into())
        });
        let rows = self.friends();
        let content: Ui<'_> = if self.data.contacts.is_null() {
            container(kit.loading("正在加载好友…")).center(Fill).into()
        } else if rows.is_empty() {
            let (icon, message) = if query.trim().is_empty() {
                (icon!("contacts"), "暂无好友")
            } else {
                (icon!("search"), "未找到好友")
            };
            kit.empty_state(Some(icon), message, "", Vec::new())
        } else {
            let list = column(rows.into_iter().enumerate().map(|(index, row)| {
                let id = row.id();
                match row {
                    Row::Header { group, count, open } => {
                        self.friend_header(group, count, open, id, index == 0)
                    }
                    Row::Friend(user) => self.friend_row(user, id, index == 0),
                }
            }));
            kit.scroll(list)
                .id(LIST)
                .remember_y(&self.people.friends.above)
                .height(Fill)
                .into()
        };
        let content = press(content)
            .width(Fill)
            .height(Fill)
            .skip_focus()
            .on_context(|spot| Event::GroupMenu(String::new(), spot).into());
        let add = kit
            .button("添加好友", Look::Footer)
            .on_press_maybe(self.connected.then_some(Action::Show(Dialog::AddFriend)));
        kit.list_dialog(
            "好友",
            self.list_height(),
            column![self.list_search(search), content],
            vec![add.into()],
        )
    }

    fn friend_header(
        &self,
        group: &str,
        count: usize,
        open: bool,
        id: String,
        first: bool,
    ) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let chevron = if open {
            icon!("chevron-down")
        } else {
            icon!("chevron-right")
        };
        let label = kit.elide(group, Size::Body, kit.semibold_font(), 320.);
        let content = row![
            kit.glyph(chevron, 16, rgb(c.text_secondary)),
            space::horizontal().width(8),
            kit.semibold(label, Size::Body),
            space::horizontal(),
            kit.secondary(count.to_string(), Size::Meta)
        ]
        .align_y(Center);
        let named = group.to_owned();
        let header = press(container(content).center_y(Fill))
            .width(Fill)
            .height(38)
            .padding(iced::Padding::ZERO.left(12).right(16))
            .on_press(Event::Toggle(named.clone()).into())
            .on_context(move |spot| Event::GroupMenu(named.clone(), spot).into());
        let header = self.list_row(header, id, first).look(kit, Look::Row);
        self.drop_target(header, group)
    }

    fn friend_row<'a>(&'a self, user: &'a Value, id: String, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let friend = number(&user["id"]);
        let mut row = kit
            .person(self.user_row(user, self.list_width()))
            .on_context(move |spot| Event::Menu(friend, spot).into())
            .on_drag(Event::Drag(friend).into());
        if self.connected {
            row = row.on_press(PeopleAction::Chat(friend).into());
        }
        self.drop_target(self.list_row(row, id, first), string(&user["group"]))
    }
}

pub(super) fn remove_friend(user: i64, name: &str) -> Confirm {
    Confirm::new(
        "删除好友",
        format!("删除与 {name} 的好友关系？双方将无法继续发送新消息，聊天记录和群成员资格会保留。"),
        "删除好友",
        Event::Remove(user).into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contacts() -> Value {
        json!({
            "groups": ["同事", "家人", "空组"],
            "users": [
                {"id":1,"username":"alice","group":""},
                {"id":2,"username":"chen","nickname":"陈默","group":"同事"},
                {"id":3,"username":"bob","remark":"老王","group":"家人"},
            ]
        })
    }

    fn ids(query: &str, collapsed: &[&str]) -> Vec<String> {
        let collapsed = collapsed.iter().map(|name| (*name).to_owned()).collect();
        list(&contacts(), query, &collapsed)
            .iter()
            .map(Row::id)
            .collect()
    }

    #[test]
    fn dragging_only_highlights_a_different_group_for_a_current_friend() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.data.contacts = contacts();
        assert!(!app.moves_to("家人"));
        let _ = app.friends_update(Event::Drag(2));
        assert!(!app.moves_to("同事"));
        assert!(app.moves_to("家人"));
        assert!(app.moves_to(""));
        app.connected = false;
        assert!(!app.moves_to("家人"));
        app.connected = true;
        app.data.contacts = Value::Null;
        assert!(!app.moves_to("家人"));
    }

    #[test]
    fn ungrouped_friends_come_first_and_empty_groups_keep_their_header() {
        assert_eq!(
            ids("", &[]),
            [
                "friend:1",
                "friend-group:家人",
                "friend:3",
                "friend-group:空组",
                "friend-group:同事",
                "friend:2"
            ]
        );
    }

    #[test]
    fn collapsed_groups_hide_friends_only_while_not_searching() {
        assert!(!ids("", &["同事"]).contains(&"friend:2".into()));
        assert_eq!(ids("CHEN", &["同事"]), ["friend-group:同事", "friend:2"]);
        assert_eq!(ids("老王", &[]), ["friend-group:家人", "friend:3"]);
        assert!(ids("没有", &[]).is_empty());
    }

    #[test]
    fn groups_are_hidden_without_any_friend() {
        let contacts = json!({"groups":["同事"],"users":[]});
        assert!(list(&contacts, "", &BTreeSet::new()).is_empty());
    }
}
