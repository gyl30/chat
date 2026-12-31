use super::*;
use iced::widget::column;

const MIN_HEIGHT: f32 = 365.;
const MAX_HEIGHT: f32 = 620.;

#[derive(Default)]
pub(crate) struct Profile {
    turn: u64,
    user: i64,
    data: Value,
    pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Relation {
    Own,
    Friend,
    /// 对方发来了好友申请。
    Incoming,
    /// 已向对方发出好友申请。
    Outgoing,
    Stranger,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Loaded(u64, Answer),
    Request(i64),
    Respond(i64, bool),
    Responded(i64, bool, Result<(), String>),
    Mute(i64, bool),
    Block(i64, bool),
    Blocked(bool, Result<(), String>),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Profile(event).into()
    }
}

/// 与已显示的名称重复的内容不再单独列出。
fn fields(profile: &Value, remark: &str) -> Vec<(&'static str, String)> {
    let login = string(&profile["username"]);
    let nickname = string(&profile["nickname"]);
    let shown = [remark, nickname, login]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    let mut fields = vec![("用户名", login)];
    if nickname != login && nickname != shown {
        fields.push(("昵称", nickname));
    }
    if remark != login && remark != nickname && remark != shown {
        fields.push(("好友备注", remark));
    }
    fields.push(("简介", string(&profile["signature"])));
    fields
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(label, value)| (label, value.to_owned()))
        .collect()
}

impl App {
    pub(super) fn relation(&self, user: i64) -> Relation {
        let asked = |list: &Value| items(list).iter().any(|entry| entry["user"]["id"] == user);
        if user == self.user {
            Relation::Own
        } else if self.is_friend(user) {
            Relation::Friend
        } else if asked(&self.data.requests["incoming"]) {
            Relation::Incoming
        } else if asked(&self.data.requests["outgoing"]) {
            Relation::Outgoing
        } else {
            Relation::Stranger
        }
    }

    pub(super) fn open_profile(&mut self, user: i64) -> Task<Action> {
        self.people.profile = Profile {
            user,
            data: self.known_user(user),
            ..Profile::default()
        };
        let load = self.load_profile();
        let room = number(&self.direct_room(user)["id"]);
        Task::batch([load, self.probe_history(room)])
    }

    /// 资料返回之前先用已有的名称。
    fn known_user(&self, user: i64) -> Value {
        if user == self.user {
            return json!({"username":self.account.username,"nickname":self.sidebar.nickname});
        }
        let requests = &self.data.requests;
        let asked = items(&requests["incoming"])
            .iter()
            .chain(items(&requests["outgoing"]))
            .map(|entry| &entry["user"]);
        items(&self.data.contacts["users"])
            .iter()
            .chain(&self.data.members)
            .chain(asked)
            .find(|known| known["id"] == user)
            .map(|known| json!({"username":known["username"],"nickname":known["nickname"]}))
            .unwrap_or_default()
    }

    fn load_profile(&mut self) -> Task<Action> {
        if !self.connected {
            return Task::none();
        }
        let turn = self.people.next_turn();
        self.people.profile.turn = turn;
        let user = self.people.profile.user;
        self.ask("get_user_profile", json!({"user":user}), move |result| {
            PeopleAction::Profile(Event::Loaded(turn, result))
        })
    }

    pub(super) fn profile_changed(&mut self, method: &str, params: &Value) -> Task<Action> {
        let user = self.people.profile.user;
        if method == "profile_changed"
            && params["user"] == user
            && (self.dialogs.contains(&Dialog::User(user)) || user == self.user)
        {
            return self.load_profile();
        }
        Task::none()
    }

    /// 自己的资料，返回之前只有名称。
    pub(crate) fn own_profile(&self) -> &Value {
        &self.people.profile.data
    }

    pub(crate) fn reload_own_profile(&mut self) -> Task<Action> {
        if self.people.profile.user == self.user {
            self.load_profile()
        } else {
            Task::none()
        }
    }

    pub(super) fn profile_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Loaded(turn, result) if turn == self.people.profile.turn => match result {
                Ok(profile) => self.people.profile.data = profile,
                Err(reason) => self.fail(reason),
            },
            Event::Loaded(..) => {}
            Event::Request(user) => {
                self.people.profile.pending = true;
                return self.ask("send_friend_request", json!({"user":user}), move |result| {
                    PeopleAction::AddFriend(super::add_friend::Event::Sent(user, result.map(drop)))
                });
            }
            Event::Respond(user, accept) => {
                self.people.profile.pending = true;
                return self.ask(
                    "respond_friend_request",
                    json!({"user":user,"accept":accept}),
                    move |result| {
                        PeopleAction::Profile(Event::Responded(user, accept, result.map(drop)))
                    },
                );
            }
            Event::Responded(user, accept, result) => {
                self.people.profile.pending = false;
                match result {
                    Ok(()) => {
                        if !accept {
                            self.remove_dialog(&Dialog::User(user));
                        }
                        self.reload_contacts();
                    }
                    Err(reason) => self.fail(reason),
                }
            }
            Event::Mute(room, muted) => {
                let level = if muted { 2 } else { 0 };
                return self.ask(
                    "set_notification_level",
                    json!({"conversation":room,"level":level}),
                    |result| PeopleAction::Changed(result.map(drop)),
                );
            }
            Event::Block(user, block) => {
                self.people.profile.pending = true;
                let method = if block { "block_user" } else { "unblock_user" };
                return self.ask(method, json!({"user":user}), move |result| {
                    PeopleAction::Profile(Event::Blocked(block, result.map(drop)))
                });
            }
            Event::Blocked(block, result) => {
                self.people.profile.pending = false;
                match result {
                    Ok(()) => self.reload_contacts(),
                    Err(reason) => {
                        let action = if block { "拉黑" } else { "取消拉黑" };
                        self.fail(format!("{action}失败：{reason}"));
                    }
                }
            }
        }
        Task::none()
    }

    pub(super) fn friend_requested(
        &mut self,
        user: i64,
        result: Result<(), String>,
    ) -> Task<Action> {
        self.people.profile.pending = false;
        match result {
            Ok(()) => {
                let known = &self.people.profile.data;
                let name = string(&known["username"]).to_owned();
                self.remove_dialog(&Dialog::User(user));
                self.reload_contacts();
                self.notify(format!("已向 {name} 发送好友申请，等待对方验证"));
            }
            Err(reason) => self.fail(reason),
        }
        Task::none()
    }

    pub(super) fn profile_view(&self, user: i64) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let contact = find(items(&self.data.contacts["users"]), user);
        let relation = self.relation(user);
        let mut entries = self.history_entries();
        entries.extend(self.contact_entries(user, relation));
        let mut body = column![self.profile_header(user, relation)]
            .spacing(f32::from(sizes.body_spacing))
            .padding(margins(sizes.body_margins));
        let details = fields(&self.people.profile.data, string(&contact["remark"]));
        if !details.is_empty() {
            body = body.push(self.profile_fields(details));
        }
        if relation == Relation::Own {
            body = body.push(self.own_entries());
        } else if !entries.is_empty() {
            body = body.push(column(entries).padding(margins(sizes.shared_margins)));
        }
        self.profile_dialog(body)
    }

    /// 标题栏以下是灰色背景的滚动区，高度随内容变化。
    fn profile_dialog<'a>(&self, body: iced::widget::Column<'a, Action>) -> Ui<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let canvas = rgb(kit.colors().canvas);
        let edges = margins(sizes.margins);
        let bar = margins(kit.metrics().dialog.title_margins);
        let title = f32::from(kit.metrics().dialog.close_button) + bar.top + bar.bottom;
        let least = MIN_HEIGHT - title - edges.top - edges.bottom;
        let page = container(row![
            space::horizontal().width(0).height(least),
            kit.scroll(body).width(Fill).height(iced::Shrink)
        ])
        .style(move |_| container::background(canvas));
        let content = column![kit.dialog_title("", None), page].padding(edges);
        let width = f32::from(kit.metrics().dialog.medium_width);
        container(kit.dialog_box(content, width, iced::Shrink))
            .max_height(MAX_HEIGHT)
            .into()
    }

    fn profile_header(&self, user: i64, relation: Relation) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let profile = &self.people.profile.data;
        let contact = find(items(&self.data.contacts["users"]), user);
        let shown = if string(&contact["remark"]).is_empty() {
            name(profile)
        } else {
            string(&contact["remark"])
        };
        let status = match relation {
            Relation::Own => "我的账号",
            Relation::Friend if self.data.presence.is_online(user) => "在线",
            Relation::Friend => "已是好友",
            Relation::Outgoing => "已发出申请，等待对方同意",
            Relation::Stranger => "还不是好友",
            Relation::Incoming => "",
        };
        let mut header = column![
            self.avatar_sized(string(&profile["username"]), user, false, sizes.avatar),
            kit.semibold(shown.to_owned(), Size::Display)
                .align_x(Center),
        ]
        .width(Fill)
        .align_x(Center)
        .spacing(f32::from(sizes.header_spacing))
        .padding(margins(sizes.header_margins));
        if !status.is_empty() {
            header = header.push(kit.secondary(status, Size::Body));
        }
        let enabled = self.connected && !self.people.profile.pending;
        if let Some(actions) = self.profile_actions(user, relation, enabled) {
            header = header.push(actions);
        }
        let surface = rgb(kit.colors().surface);
        container(header)
            .style(move |_| container::background(surface))
            .into()
    }

    fn profile_actions(&self, user: i64, relation: Relation, enabled: bool) -> Option<Ui<'_>> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let when = |action: Action| enabled.then_some(action);
        let mut tiles = row![].spacing(f32::from(sizes.actions_spacing));
        match relation {
            Relation::Incoming => {
                let button = |label, accept| {
                    kit.pill(label, accept, when(Event::Respond(user, accept).into()))
                        .width(f32::from(sizes.decision_button_min_width))
                };
                let buttons = row![button("拒绝", false), button("接受", true)]
                    .spacing(f32::from(sizes.decision_spacing))
                    .padding(margins(sizes.decision_margins));
                return Some(buttons.into());
            }
            Relation::Friend => {
                let chat = when(PeopleAction::Chat(user).into());
                tiles = tiles.push(kit.tile(icon!("chat"), "消息", false, chat));
                let room = self.direct_room(user);
                if let Some(id) = room["id"].as_i64() {
                    tiles = tiles.push(self.mute_tile(room, when(self.mute_action(id))));
                }
            }
            Relation::Stranger => {
                let add = when(Event::Request(user).into());
                tiles = tiles.push(kit.tile(icon!("user-plus"), "添加好友", false, add));
            }
            Relation::Own => {
                return Some(self.own_actions(self.people.profile.data["id"].is_i64()));
            }
            Relation::Outgoing => return None,
        }
        Some(tiles.into())
    }

    pub(super) fn mute_action(&self, room: i64) -> Action {
        let muted = sidebar::muted(find(&self.data.conversations, room), now());
        Event::Mute(room, !muted).into()
    }

    pub(super) fn mute_tile(&self, room: &Value, action: Option<Action>) -> Press<'static> {
        let (icon, label) = if sidebar::muted(room, now()) {
            (icon!("bell-off"), "取消静音")
        } else {
            (icon!("bell"), "静音")
        };
        self.kit().tile(icon, label, false, action)
    }

    fn profile_fields(&self, fields: Vec<(&'static str, String)>) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().profile;
        let rows = fields.into_iter().map(|(label, value)| {
            let copy = (label == "用户名").then(|| {
                kit.quiet_tool(
                    icon!("copy"),
                    sizes.copy_button,
                    "复制用户名",
                    Some(PeopleAction::Copy(value.clone()).into()),
                )
            });
            let labels = column![
                kit.text(value, Size::Body),
                kit.secondary(label, Size::Meta)
            ]
            .spacing(f32::from(sizes.label_spacing))
            .width(Fill);
            row![labels].push(copy).align_y(Center).into()
        });
        column(rows)
            .spacing(f32::from(sizes.info_spacing))
            .padding(margins(sizes.info_margins))
            .into()
    }

    fn contact_entries(&self, user: i64, relation: Relation) -> Vec<Ui<'_>> {
        if relation == Relation::Own {
            return Vec::new();
        }
        let kit = self.kit();
        let enabled = self.connected && !self.people.profile.pending;
        let login = string(&self.people.profile.data["username"]);
        let danger = |icon, label, action: Action| {
            kit.entry(Line {
                danger: true,
                chevron: false,
                ..Line::new(icon, label, enabled.then_some(action))
            })
            .into()
        };
        let mut entries = Vec::new();
        if relation == Relation::Friend {
            entries.push(danger(
                icon!("user-minus"),
                "删除好友",
                Action::Ask(super::friends::remove_friend(user, login)),
            ));
        }
        let blocked = self.data.blocks.iter().any(|other| other["id"] == user);
        entries.push(if blocked {
            danger(
                icon!("ban"),
                "取消拉黑",
                Event::Block(user, false).into(),
            )
        } else {
            danger(
                icon!("ban"),
                "拉黑",
                Action::Ask(Confirm::new(
                    format!("拉黑 {login}"),
                    "拉黑后，对方无法给你发消息、加你为好友或拉你进群；你也不能给对方发消息。已有的好友关系和聊天记录会保留，可随时取消拉黑。",
                    "拉黑",
                    Event::Block(user, true).into(),
                )),
            )
        });
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_and_empty_values_are_not_listed() {
        let labels = |profile: Value, remark: &str| -> Vec<&'static str> {
            fields(&profile, remark)
                .into_iter()
                .map(|(label, _)| label)
                .collect()
        };
        let chen = json!({"username":"chen","nickname":"陈默","signature":"你好"});
        assert_eq!(labels(chen.clone(), ""), ["用户名", "简介"]);
        assert_eq!(labels(chen.clone(), "老陈"), ["用户名", "昵称", "简介"]);
        assert_eq!(labels(chen, "陈默"), ["用户名", "简介"]);
        assert_eq!(
            labels(json!({"username":"bob","nickname":"bob"}), ""),
            ["用户名"]
        );
        assert!(labels(Value::Null, "").is_empty());
    }

    #[test]
    fn a_request_from_either_side_is_not_a_friendship() {
        let mut app = App {
            user: 1,
            ..App::default()
        };
        app.data.contacts = json!({"users":[{"id":2}]});
        app.data.requests = json!({"incoming":[{"user":{"id":3}}],"outgoing":[{"user":{"id":4}}]});
        let relations: Vec<_> = (1..=5).map(|user| app.relation(user)).collect();
        use Relation::*;
        assert_eq!(relations, [Own, Friend, Incoming, Outgoing, Stranger]);
    }
}
