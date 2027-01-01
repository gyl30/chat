use super::{room::Event as RoomEvent, *};
use iced::widget::column;

const SEARCH: &str = "member-search";
const AVATAR: u16 = 48;
const MORE: u16 = 28;
const MAX_ADMINS: usize = 3;
const EMPTY_HEIGHT: f32 = 70.;
const MUTES: [(&str, i64); 5] = [
    ("解除禁言", 0),
    ("10 分钟", 600),
    ("1 小时", 3600),
    ("24 小时", 86400),
    ("永久禁言", -1),
];

#[derive(Clone, Debug)]
pub(crate) enum Event {
    ToggleSearch,
    Query(String),
    Select(i64),
    Hover(i64),
    Leave(i64),
    Menu(i64, Spot),
    /// 行右侧的更多按钮，菜单与按钮右边对齐。
    More(i64, Spot),
    AskMute(i64),
    MuteFor(usize),
    Mute,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        RoomEvent::Members(event).into()
    }
}

fn row_id(user: i64) -> String {
    format!("member:{user}")
}

fn rank(member: &Value) -> u8 {
    match string(&member["role"]) {
        "owner" => 0,
        "admin" => 1,
        _ => 2,
    }
}

fn badge(member: &Value, own: bool) -> &'static str {
    match (rank(member), own) {
        (0, false) => "群主",
        (0, true) => "群主 · 你",
        (1, false) => "管理员",
        (1, true) => "管理员 · 你",
        (_, true) => "你",
        (_, false) => "",
    }
}

/// 在线状态和禁言期限，禁言只对普通成员有效。
fn status(member: &Value, online: bool, now: i64) -> String {
    let until = number(&member["speech_until"]);
    let mute = if rank(member) != 2 {
        String::new()
    } else if until == -1 {
        "永久禁言".into()
    } else if until > now {
        format!("禁言至 {}", date(&member["speech_until"], "%m-%d %H:%M:%S"))
    } else {
        String::new()
    };
    match (online, mute.is_empty()) {
        (true, true) => "在线".into(),
        (true, false) => format!("在线 · {mute}"),
        (false, _) => mute,
    }
}

/// 我能对这位成员做的管理操作。
#[derive(Debug, Default, PartialEq, Eq)]
struct Rights {
    /// 设为或取消管理员。
    admin: Option<bool>,
    transfer: bool,
    remove: bool,
    mute: bool,
}

fn rights(members: &[Value], me: i64, target: i64) -> Rights {
    let mine = rank(find(members, me));
    let member = find(members, target);
    let theirs = rank(member);
    if mine == 2 || member.is_null() || target == me || theirs <= mine {
        return Rights::default();
    }
    let owner = mine == 0;
    let admins = members.iter().filter(|member| rank(member) == 1).count();
    Rights {
        admin: match theirs {
            1 if owner => Some(false),
            2 if owner && admins < MAX_ADMINS => Some(true),
            _ => None,
        },
        transfer: owner && theirs == 1,
        remove: true,
        mute: theirs == 2,
    }
}

impl App {
    pub(super) fn sort_members(&mut self) {
        self.people.room.members.sort_by(|a, b| {
            rank(a)
                .cmp(&rank(b))
                .then_with(|| natural_compare(name(a), name(b)))
        });
    }

    fn shown_members(&self) -> Vec<&Value> {
        let state = &self.people.room;
        let needle = needle(state.query.as_deref().unwrap_or_default());
        state
            .members
            .iter()
            .filter(|member| needle.is_empty() || contains(member, &needle))
            .collect()
    }

    pub(super) fn member_rows(&self) -> Rows {
        Rows {
            scroll: super::room::SCROLL,
            search: SEARCH,
            ids: self
                .shown_members()
                .iter()
                .map(|member| row_id(number(&member["id"])))
                .collect(),
        }
    }

    pub(super) fn members_update(&mut self, event: Event) -> Task<Action> {
        let state = &mut self.people.room;
        match event {
            Event::ToggleSearch => {
                if state.query.take().is_none() {
                    state.query = Some(String::new());
                    return operation::focus(SEARCH);
                }
            }
            Event::Query(query) => state.query = Some(query),
            Event::Select(user) => self.people.current = Some(row_id(user)),
            Event::Hover(user) => state.hovered = user,
            Event::Leave(user) if state.hovered == user => state.hovered = 0,
            Event::Leave(_) => {}
            Event::Menu(user, spot) => {
                self.people.current = Some(row_id(user));
                return self.handle(Popup::at_cursor(spot, self.member_menu(user)));
            }
            Event::More(user, spot) => {
                self.people.current = Some(row_id(user));
                return self.handle(Popup::below_right(spot, self.member_menu(user)));
            }
            Event::AskMute(user) => {
                state.muting = (user, 1);
                let room = state.id;
                return self.show(Dialog::MuteMember(room, user));
            }
            Event::MuteFor(index) => state.muting.1 = index,
            Event::Mute => {
                let (user, index) = state.muting;
                let room = state.id;
                self.remove_dialog(&Dialog::MuteMember(room, user));
                return self.room_request(
                    "set_group_member_mute",
                    json!({"conversation":room,"user":user,"seconds":MUTES[index].1}),
                );
            }
        }
        Task::none()
    }

    fn member_menu(&self, user: i64) -> Vec<Entry> {
        let state = &self.people.room;
        let room = state.id;
        let login = string(&find(&state.members, user)["username"]);
        let request = |method, params| Action::from(RoomEvent::Do(method, params));
        let target = json!({"conversation":room,"user":user});
        let mut entries = vec![Entry::plain("个人资料", Action::Show(Dialog::User(user)))];
        if !self.room_ready() {
            return entries;
        }
        let rights = rights(&state.members, self.user, user);
        if let Some(admin) = rights.admin {
            entries.push(Entry::plain(
                if admin {
                    "设为管理员"
                } else {
                    "取消管理员"
                },
                request(
                    "set_group_admin",
                    json!({"conversation":room,"user":user,"admin":admin}),
                ),
            ));
        }
        if rights.transfer {
            entries.push(Entry::plain(
                "转让群主",
                Action::Ask(Confirm::new(
                    "转让群主",
                    format!("将群主转让给 {login}？你将成为管理员，之后可以退出群聊。"),
                    "转让群主",
                    request("transfer_group_owner", target.clone()),
                )),
            ));
        }
        if rights.remove {
            entries.push(Entry::plain(
                "移除成员",
                Action::Ask(Confirm::new(
                    "移除成员",
                    format!("将 {login} 移出群聊？对方将无法继续访问群，重新加入需要邀请。"),
                    "移除成员",
                    request("remove_group_member", target),
                )),
            ));
        }
        if rights.mute {
            entries.push(Entry::plain("成员禁言", Event::AskMute(user).into()));
            entries.push(Entry::plain(
                "封禁成员",
                Action::Ask(Confirm::new(
                    "封禁成员",
                    format!("将 {login} 移出群聊？解除封禁前，对方无法重新加入。"),
                    "封禁成员",
                    request(
                        "group_governance",
                        json!({"conversation":room,"action":"ban","user":user}),
                    ),
                )),
            ));
        }
        entries
    }

    pub(super) fn members_section(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.room;
        let sizes = &kit.metrics().group;
        let heading = if state.members.is_empty() {
            "成员".into()
        } else {
            self.member_count()
        };
        let tool = |icon, hint, action| kit.quiet_tool(icon, sizes.header_button, hint, action);
        let invite = (state.available && self.manages_room()).then(|| {
            let ready = self.room_ready() && !self.data.contacts.is_null();
            tool(
                icon!("user-plus"),
                "邀请好友",
                ready.then_some(Action::Show(Dialog::Invite(state.id))),
            )
        });
        let header = row![
            kit.glyph(icon!("groups"), 23, rgb(kit.colors().text_secondary)),
            kit.semibold(heading, Size::Body),
            space::horizontal(),
            tool(
                icon!("search"),
                "搜索成员",
                Some(Event::ToggleSearch.into())
            ),
        ]
        .push(invite)
        .spacing(6)
        .align_y(Center);
        let mut section = column![header].spacing(f32::from(sizes.overview_spacing));
        if let Some(query) = &state.query {
            section = section.push(kit.search("搜索成员", query, |field| {
                field
                    .id(SEARCH)
                    .on_input(|query| Event::Query(query).into())
            }));
        }
        let members = self.shown_members();
        if members.is_empty() && !state.members.is_empty() {
            let empty = container(kit.secondary("未找到成员", Size::Title))
                .center_x(Fill)
                .center_y(EMPTY_HEIGHT);
            return section.push(empty).into();
        }
        section
            .push(column(
                members.into_iter().map(|member| self.member_row(member)),
            ))
            .into()
    }

    fn member_row<'a>(&'a self, member: &'a Value) -> Ui<'a> {
        let kit = self.kit();
        let state = &self.people.room;
        let id = number(&member["id"]);
        let row_id = row_id(id);
        let selected = self.people.current.as_ref() == Some(&row_id);
        let label = badge(member, id == self.user);
        let label_width = kit.width(label, Size::Meta, kit.regular_font()).ceil();
        let manageable = rights(&state.members, self.user, id) != Rights::default();
        let mut trailing = row![kit.secondary(label, Size::Meta)].align_y(Center);
        let mut width = label_width;
        if manageable {
            let more: Ui<'_> = if selected || state.hovered == id {
                press(
                    container(kit.glyph(icon!("more"), 20, rgb(kit.colors().text_secondary)))
                        .center(f32::from(MORE)),
                )
                .skip_focus()
                .on_press_at(move |spot| Event::More(id, spot).into())
                .look(kit, Look::Navigation)
                .into()
            } else {
                space::horizontal().width(f32::from(MORE)).into()
            };
            trailing = trailing.push(space::horizontal().width(8)).push(more);
            width += 8. + f32::from(MORE);
        }
        let online = self.data.presence.is_online(id);
        let colors = kit.colors();
        let person = Person {
            avatar: self.list_avatar(name(member), id, AVATAR),
            avatar_size: AVATAR,
            on_avatar: Some(Action::Show(Dialog::User(id))),
            name: name(member).to_owned(),
            about: status(member, online, now()),
            about_color: if online {
                colors.online
            } else {
                colors.text_secondary
            },
            online,
            trailing: (width > 0.).then(|| (trailing.into(), width)),
            height: kit.metrics().list.member_row_height,
            width: f32::from(kit.metrics().dialog.medium_width) - 34.,
        };
        let row = kit
            .person(person)
            .on_press(Event::Select(id).into())
            .on_double(Action::Show(Dialog::User(id)))
            .on_enter(Action::Show(Dialog::User(id)))
            .on_context(move |spot| Event::Menu(id, spot).into());
        let first = state.members.first().is_some_and(|first| first["id"] == id);
        mouse_area(self.list_row(row, row_id, first))
            .on_enter(Event::Hover(id).into())
            .on_exit(Event::Leave(id).into())
            .into()
    }

    pub(super) fn mute_view(&self) -> Ui<'_> {
        let state = &self.people.room;
        let (user, index) = state.muting;
        let options = MUTES
            .iter()
            .enumerate()
            .map(|(index, (label, _))| ((*label).to_owned(), Event::MuteFor(index).into()))
            .collect();
        let kit = self.kit();
        kit.question(
            "成员禁言",
            string(&find(&state.members, user)["username"]),
            kit.combo(options, index),
            0.,
            Event::Mute.into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members() -> Vec<Value> {
        vec![
            json!({"id":1,"role":"owner"}),
            json!({"id":2,"role":"admin"}),
            json!({"id":3,"role":"admin"}),
            json!({"id":4,"role":"member","speech_until":50}),
        ]
    }

    #[test]
    fn nobody_manages_an_equal_or_higher_role() {
        let members = members();
        assert_eq!(rights(&members, 2, 3), Rights::default());
        assert_eq!(rights(&members, 2, 1), Rights::default());
        assert_eq!(rights(&members, 1, 1), Rights::default());
        assert_eq!(rights(&members, 4, 2), Rights::default());
        assert_eq!(
            rights(&members, 2, 4),
            Rights {
                remove: true,
                mute: true,
                ..Rights::default()
            }
        );
        assert_eq!(
            rights(&members, 1, 2),
            Rights {
                admin: Some(false),
                transfer: true,
                remove: true,
                mute: false,
            }
        );
    }

    #[test]
    fn a_fourth_admin_cannot_be_appointed() {
        let mut members = members();
        assert_eq!(rights(&members, 1, 4).admin, Some(true));
        members.push(json!({"id":5,"role":"admin"}));
        assert_eq!(rights(&members, 1, 4).admin, None);
    }

    #[test]
    fn an_expired_mute_is_not_shown() {
        let member = &members()[3];
        assert!(status(member, true, 10).starts_with("在线 · 禁言至 "));
        assert_eq!(status(member, true, 60), "在线");
        assert_eq!(status(member, false, 60), "");
        assert_eq!(
            status(&json!({"role":"member","speech_until":-1}), false, 0),
            "永久禁言"
        );
        assert_eq!(
            status(&json!({"role":"admin","speech_until":-1}), false, 0),
            ""
        );
    }

    #[test]
    fn badges_name_the_role_and_yourself() {
        let members = members();
        assert_eq!(badge(&members[0], true), "群主 · 你");
        assert_eq!(badge(&members[1], false), "管理员");
        assert_eq!(badge(&members[3], true), "你");
        assert_eq!(badge(&members[3], false), "");
    }
}
