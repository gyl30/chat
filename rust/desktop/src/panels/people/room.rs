use super::{join::format_token, *};
use iced::widget::{column, text_editor};

pub(super) const SCROLL: &str = "room-overview";
const BACK_GAP: f32 = 6.;
const BODY_MARGINS: f32 = 42.;
const PIN_LENGTH: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Overview,
    Manage,
    Governance,
    Requests,
}

/// 群资料弹窗。成员和邀请码属于弹窗，与正在聊天的会话无关。
#[derive(Default)]
pub(crate) struct Room {
    turn: u64,
    pub(super) id: i64,
    pub(super) page: Page,
    pub(super) members: Vec<Value>,
    /// 成员加载成功之后才能操作，断线后需要重新打开。
    pub(super) available: bool,
    pub(super) pending: bool,
    pub(super) invite: String,
    pub(super) governance: super::governance::Governance,
    /// 生成邀请码后立即复制。
    copy_invite: bool,
    overview_y: f32,
    /// 成员搜索的内容，None 表示没有打开搜索框。
    pub(super) query: Option<String>,
    pub(super) hovered: i64,
    /// 正在设置禁言的成员和选中的时长。
    pub(super) muting: (i64, usize),
    pub(super) title: Edited,
    pub(super) notice: text_editor::Content,
    /// 服务器上的公告，用来判断有没有未保存的修改。
    pub(super) saved_notice: String,
    pub(super) description: text_editor::Content,
    announcement: text_editor::Content,
}

/// 输入框内容和服务器上的原值。没有修改时跟随服务器更新。
#[derive(Debug, Default, PartialEq)]
pub(super) struct Edited {
    pub text: String,
    pub saved: String,
}

impl Edited {
    fn follow(&mut self, value: &str) {
        if self.saved == value {
            return;
        }
        if self.text == self.saved {
            self.text = value.into();
        }
        self.saved = value.into();
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Loaded(u64, Answer),
    InviteLoaded(u64, Answer),
    Show(Page),
    Scrolled(i64, f32),
    /// 执行群操作，完成前其他操作不可用。
    Do(&'static str, Value),
    Done(i64, &'static str, Answer),
    CopyInvite,
    ReadAnnouncement,
    Announcement(text_editor::Action),
    Members(super::members::Event),
    Manage(super::manage::Event),
    Governance(super::governance::Event),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Room(event).into()
    }
}

impl Room {
    fn role(&self, user: i64) -> &str {
        string(&find(&self.members, user)["role"])
    }

    pub(super) fn is_open(&self, dialogs: &[Dialog]) -> bool {
        dialogs.contains(&Dialog::Room(self.id))
    }
}

impl App {
    pub(super) fn room(&self) -> &Value {
        find(&self.data.conversations, self.people.room.id)
    }

    pub(super) fn room_member_ids(&self) -> BTreeSet<i64> {
        self.people
            .room
            .members
            .iter()
            .map(|member| number(&member["id"]))
            .collect()
    }

    pub(super) fn owns_room(&self) -> bool {
        self.people.room.role(self.user) == "owner"
    }

    pub(super) fn manages_room(&self) -> bool {
        matches!(self.people.room.role(self.user), "owner" | "admin")
    }

    /// 没有正在进行的操作，可以执行新的操作。
    pub(super) fn room_ready(&self) -> bool {
        self.connected && self.people.room.available && !self.people.room.pending
    }

    pub(super) fn open_room(&mut self, id: i64) -> Task<Action> {
        self.people.room = Room {
            id,
            ..Room::default()
        };
        self.room_changed();
        let manages = number(&self.room()["speech_role"]) > 0;
        Task::batch([
            self.load_members(),
            self.probe_history(Dialog::Room(id), id),
            if manages {
                self.open_requests(Some(id))
            } else {
                Task::none()
            },
        ])
    }

    pub(super) fn load_members(&mut self) -> Task<Action> {
        if !self.connected || self.people.room.id == 0 {
            return Task::none();
        }
        let turn = self.people.next_turn();
        self.people.room.turn = turn;
        let room = self.people.room.id;
        self.ask("get_members", json!({"conversation":room}), move |result| {
            PeopleAction::Room(Event::Loaded(turn, result))
        })
    }

    fn load_invite(&mut self) -> Task<Action> {
        let (room, turn) = (self.people.room.id, self.people.room.turn);
        self.ask(
            "get_group_invite",
            json!({"conversation":room}),
            move |result| PeopleAction::Room(Event::InviteLoaded(turn, result)),
        )
    }

    /// 会话信息更新后同步输入框；群不在了就关闭弹窗。
    pub(super) fn room_changed(&mut self) {
        let state = &mut self.people.room;
        if state.id == 0 {
            return;
        }
        let room = find(&self.data.conversations, state.id);
        if room.is_null() {
            if state.is_open(&self.dialogs) {
                self.close_dialogs();
            }
            return;
        }
        state.title.follow(string(&room["username"]));
        let notice = string(&room["announcement"]);
        if state.saved_notice != notice {
            if state.notice.text() == state.saved_notice {
                state.notice = text_editor::Content::with_text(notice);
            }
            state.saved_notice = notice.into();
        }
    }

    pub(super) fn room_notified(&mut self, method: &str, params: &Value) -> Task<Action> {
        let state = &self.people.room;
        if method == "conversation"
            && params["conversation"] == state.id
            && params["removed"] != true
            && state.is_open(&self.dialogs)
        {
            return self.load_members();
        }
        Task::none()
    }

    /// 清空记录后不再显示已经清掉的置顶消息，不等会话列表同步。
    pub(crate) fn discard_pin(&mut self, room: i64, through: i64) {
        let mut rooms = self.data.conversations.iter_mut();
        if let Some(room) = rooms.find(|other| other["id"] == room)
            && number(&room["pinned_message"]["id"]) <= through
        {
            room["pinned_message"] = Value::Null;
        }
    }

    pub(super) fn room_offline(&mut self) {
        let open = self.people.room.is_open(&self.dialogs);
        let state = &mut self.people.room;
        state.available = false;
        state.pending = false;
        state.page = Page::Overview;
        if open {
            self.fail("连接已断开，请重连后重新打开群成员。");
        }
    }

    pub(super) fn room_update(&mut self, event: Event) -> Task<Action> {
        let room = self.people.room.id;
        let state = &mut self.people.room;
        match event {
            Event::Loaded(turn, result) if turn == state.turn => match result {
                Ok(result) => {
                    state.members = items(&result["members"]).to_vec();
                    state.available = true;
                    self.sort_members();
                    let members = self.people.room.members.clone();
                    let avatars = self.observe_avatars(&members);
                    if self.manages_room() {
                        return Task::batch([avatars, self.load_invite()]);
                    }
                    let state = &mut self.people.room;
                    state.invite.clear();
                    state.governance = Default::default();
                    state.page = Page::Overview;
                    return avatars;
                }
                Err(reason) => {
                    state.available = false;
                    self.fail(reason);
                }
            },
            Event::InviteLoaded(turn, result) if turn == state.turn => match result {
                Ok(invite) => state.invite = string(&invite["token"]).into(),
                Err(reason) => self.fail(reason),
            },
            Event::Loaded(..) | Event::InviteLoaded(..) => {}
            Event::Show(Page::Governance) => {
                if !self.room_ready() || !self.manages_room() {
                    return Task::none();
                }
                self.people.room.page = Page::Governance;
                self.people.room.governance.data = Value::Null;
                return self.room_request(
                    "group_governance",
                    json!({"conversation":room,"action":"inspect"}),
                );
            }
            Event::Show(page) => {
                state.page = page;
                return kit::unfocus();
            }
            Event::Scrolled(id, y) if id == room => state.overview_y = y,
            Event::Scrolled(..) => {}
            Event::Do(method, params) => return self.room_request(method, params),
            Event::Done(target, method, result) if target == room => {
                return self.room_finished(method, result);
            }
            Event::Done(..) => {}
            Event::CopyInvite if state.invite.is_empty() => {
                state.copy_invite = true;
                return self.room_request("create_group_invite", json!({"conversation":room}));
            }
            Event::CopyInvite => return self.copy_invite(),
            Event::ReadAnnouncement => {
                state.announcement = text_editor::Content::with_text(&state.saved_notice);
                return self.show(Dialog::Announcement(room));
            }
            Event::Announcement(change) if !change.is_edit() => {
                state.announcement.perform(change);
            }
            Event::Announcement(_) => {}
            Event::Members(event) => return self.members_update(event),
            Event::Governance(event) => return self.governance_update(event),
            Event::Manage(event) => return self.manage_update(event),
        }
        Task::none()
    }

    fn copy_invite(&mut self) -> Task<Action> {
        let token = format_token(&self.people.room.invite);
        self.notify("邀请码已复制");
        iced::clipboard::write(token)
    }

    pub(super) fn room_request(&mut self, method: &'static str, params: Value) -> Task<Action> {
        if !self.room_ready() {
            return Task::none();
        }
        self.people.room.pending = true;
        let room = self.people.room.id;
        self.ask(method, params, move |result| {
            PeopleAction::Room(Event::Done(room, method, result))
        })
    }

    fn room_finished(&mut self, method: &str, result: Answer) -> Task<Action> {
        let state = &mut self.people.room;
        state.pending = false;
        let copy = std::mem::take(&mut state.copy_invite);
        let result = match result {
            Ok(result) => result,
            Err(reason) => {
                self.fail(reason);
                return Task::none();
            }
        };
        match method {
            "group_governance" => state.governance.data = result,
            "create_group_invite" => {
                state.invite = string(&result["token"]).into();
                if copy {
                    return self.copy_invite();
                }
            }
            "revoke_group_invite" => state.invite.clear(),
            "leave_group" | "dissolve_group" => {
                let room = state.id;
                self.close_dialogs();
                if self.timeline.id == room {
                    self.close_timeline();
                }
            }
            "transfer_group_owner"
            | "remove_group_member"
            | "set_group_admin"
            | "set_group_member_mute" => return self.load_members(),
            _ => {}
        }
        Task::none()
    }

    pub(super) fn room_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.room;
        let sizes = kit.metrics();
        let (title, back, page) = match state.page {
            Page::Overview => (self.overview_title(), None, self.overview()),
            Page::Manage => (
                kit.bar_label("群管理".into(), Size::Title),
                Some(Page::Overview),
                self.manage_page(),
            ),
            Page::Governance => (
                kit.bar_label("邀请、封禁与日志".into(), Size::Title),
                Some(Page::Manage),
                self.governance_page(),
            ),
            Page::Requests => (
                kit.bar_label("入群申请".into(), Size::Title),
                Some(Page::Overview),
                self.requests_list(),
            ),
        };
        let back = back.map(|page| {
            let button = kit.tool(
                icon!("back"),
                sizes.group.header_button,
                sizes.icon.action,
                Look::Back,
                "返回群资料",
                Some(Event::Show(page).into()),
            );
            row![button, space::horizontal().width(BACK_GAP)].into()
        });
        let title = container(title)
            .width(Fill)
            .height(f32::from(sizes.group.title_height))
            .align_y(Center)
            .clip(true);
        let bar = kit.title_bar(
            back,
            title.into(),
            margins(sizes.dialog.title_margins),
            sizes.dialog.close_button.into(),
        );
        let body = column![bar, container(page).height(Fill)].padding(margins(sizes.group.margins));
        kit.dialog_box(body, f32::from(sizes.dialog.medium_width), 650.)
    }

    /// 顶部滚出可见范围后，标题栏显示群名和人数。
    fn overview_title(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = kit.metrics();
        let header = f32::from(sizes.group.identity_margins[1])
            + f32::from(kit.metrics().profile.avatar)
            + 2. * f32::from(sizes.group.identity_spacing)
            + kit.line(Size::Display)
            + kit.line(Size::Body);
        if self.people.room.overview_y < header {
            return space::horizontal().into();
        }
        let room = f32::from(sizes.dialog.medium_width)
            - 24.
            - 2. * f32::from(sizes.dialog.close_button + sizes.group.header_button);
        let title = kit.elide(name(self.room()), Size::Title, kit.semibold_font(), room);
        if sizes.title_bar.center_title {
            return kit.bar_label(title, Size::Title);
        }
        // 两行标题比标题栏高，与 Qt 相同，上下各裁掉一部分。
        let rise = f32::from(sizes.group.title_height) / 2. - kit.line(Size::Title);
        let lines = kit
            .bar_text(format!("{title}\n{}", self.member_count()), Size::Title)
            .width(Fill);
        iced::widget::pin(lines).y(rise).into()
    }

    pub(super) fn member_count(&self) -> String {
        match self.people.room.members.len() {
            0 => "正在加载成员…".into(),
            count => format!("{count} 位成员"),
        }
    }

    fn overview(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().group;
        let mut body = column![]
            .spacing(f32::from(sizes.overview_spacing))
            .padding(margins(sizes.overview_margins));
        body = body.push(self.room_details());
        let entries = self.history_entries(Dialog::Room(self.people.room.id));
        if !entries.is_empty() {
            body = body.push(column(entries));
        }
        if self.people.room.available && self.manages_room() {
            body = body.push(kit.entry(Line {
                chevron: false,
                ..Line::new(
                    icon!("user-plus"),
                    self.people.requests.count_label(),
                    Some(Event::Show(Page::Requests).into()),
                )
            }));
        }
        body = body.push(self.members_section());
        let canvas = rgb(kit.colors().canvas);
        let room = self.people.room.id;
        let page = kit
            .scroll(column![self.identity(), body])
            .initial_y(self.people.room.overview_y)
            .id(SCROLL)
            .width(Fill)
            .height(Fill)
            .on_scroll(move |place| Event::Scrolled(room, place.above).into());
        container(page)
            .style(move |_| container::background(canvas))
            .into()
    }

    fn identity(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().group;
        let room = self.room();
        let id = self.people.room.id;
        let ready = self.room_ready();
        let mut tiles = row![self.mute_tile(room, ready.then(|| self.mute_action(id)))]
            .spacing(f32::from(sizes.quick_spacing));
        if !self.people.room.members.is_empty() && !self.owns_room() {
            let leave = Action::Ask(Confirm::new(
                "退出群聊",
                "退出后将无法访问本群的聊天记录。确定退出群聊？",
                "退出群聊",
                Event::Do("leave_group", json!({"conversation":id})).into(),
            ));
            tiles = tiles.push(kit.tile(icon!("logout"), "退出群聊", true, ready.then_some(leave)));
        }
        if self.people.room.available && self.manages_room() {
            tiles = tiles.push(kit.tile(
                icon!("settings"),
                "群管理",
                false,
                Some(Event::Show(Page::Manage).into()),
            ));
        }
        let header = column![
            self.avatar_sized(name(room), id, true, kit.metrics().profile.avatar),
            kit.semibold(name(room), Size::Display).align_x(Center),
            kit.secondary(self.member_count(), Size::Body),
            tiles
        ]
        .width(Fill)
        .align_x(Center)
        .spacing(f32::from(sizes.identity_spacing))
        .padding(margins(sizes.identity_margins));
        let surface = rgb(kit.colors().surface);
        container(header)
            .style(move |_| container::background(surface))
            .into()
    }

    fn body_width(&self) -> f32 {
        let kit = self.kit();
        f32::from(kit.metrics().dialog.medium_width) - 2. - BODY_MARGINS - kit.rail_width()
    }

    /// 简介、公告、置顶消息和邀请码，全都没有时不占位置。
    fn room_details(&self) -> Option<Ui<'_>> {
        let kit = self.kit();
        let sizes = &kit.metrics().group;
        let room = self.room();
        let mut parts: Vec<Ui<'_>> = Vec::new();
        let description = string(&room["description"]);
        if !description.is_empty() {
            parts.push(kit.section_heading("群简介"));
            parts.push(kit.text(description, Size::Body).into());
        }
        let notice = string(&room["announcement"]);
        if !notice.is_empty() {
            let limit = f32::from(sizes.announcement_max_height);
            let width = self.body_width();
            parts.push(kit.section_heading("群公告"));
            parts.push(
                container(kit.selectable(
                    notice,
                    Size::Body,
                    kit.regular_font(),
                    kit.colors().text,
                    false,
                ))
                .max_height(limit)
                .clip(true)
                .into(),
            );
            if kit.wrapped_height(notice, Size::Body, width) > limit {
                parts.push(
                    kit.button("查看完整公告", Look::Link)
                        .on_press(Event::ReadAnnouncement.into())
                        .into(),
                );
            }
        }
        parts.extend(self.room_pin());
        parts.extend(self.room_invite());
        (!parts.is_empty()).then(|| {
            column(parts)
                .spacing(f32::from(sizes.details_spacing))
                .padding(margins(sizes.details_margins))
                .into()
        })
    }

    fn room_pin(&self) -> Option<Ui<'_>> {
        use unicode_segmentation::UnicodeSegmentation;
        let kit = self.kit();
        let pin = &self.room()["pinned_message"];
        let message = pin["id"].as_i64().filter(|id| *id > 0)?;
        let preview: String = if pin["deleted"] == true {
            "消息已撤回".into()
        } else {
            let words: Vec<_> = string(&pin["text"]).split_whitespace().collect();
            words.join(" ").graphemes(true).take(PIN_LENGTH).collect()
        };
        let width = self.body_width() - 26.;
        let label = kit.elide(
            &format!("置顶消息 · {preview}"),
            Size::Body,
            kit.regular_font(),
            width,
        );
        Some(
            press(
                container(
                    kit.text(label, Size::Body)
                        .wrapping(iced::widget::text::Wrapping::None),
                )
                .center_y(Fill)
                .clip(true),
            )
            .width(Fill)
            .height(f32::from(kit.metrics().control.button) + 2.)
            .padding([0, 13])
            .on_press(Action::Open(self.people.room.id, Some(message)))
            .look(kit, Look::Plain)
            .into(),
        )
    }

    fn room_invite(&self) -> Option<Ui<'_>> {
        if !self.manages_room() {
            return None;
        }
        let kit = self.kit();
        let invite = &self.people.room.invite;
        let label = if invite.is_empty() {
            "生成并复制邀请码"
        } else {
            "复制邀请码"
        };
        let copy = kit
            .button(label, Look::Plain)
            .on_press_maybe(self.room_ready().then_some(Event::CopyInvite.into()));
        let code = (!invite.is_empty()).then(|| {
            let text = format!("邀请码 · {}", format_token(invite));
            let font = kit.regular_font();
            let width = kit.hinted_width(&text, Size::Meta, font);
            let color = kit.colors().text_secondary;
            container(kit.selectable(text, Size::Meta, font, color, false))
                .max_width(width)
                .into()
        });
        Some(
            row(code.into_iter().chain([copy.into()]))
                .spacing(f32::from(kit.metrics().dialog.spacing))
                .align_y(Center)
                .into(),
        )
    }

    pub(super) fn announcement_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().dialog;
        let height = 400. - 38. - 2. * f32::from(sizes.padding);
        let text = kit.area("", &self.people.room.announcement, height, |editor| {
            editor.on_action(|change| Event::Announcement(change).into())
        });
        kit.dialog(
            "群公告",
            sizes.medium_width,
            container(text).padding(f32::from(sizes.padding)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edited_field_survives_a_server_update() {
        let mut title = Edited::default();
        title.follow("研发");
        assert_eq!(title.text, "研发");
        title.text = "研发二组".into();
        title.follow("研发中心");
        assert_eq!(title.text, "研发二组");
        assert_eq!(title.saved, "研发中心");
    }

    #[test]
    fn a_pin_disappears_only_when_the_cleared_history_reaches_it() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"pinned_message":{"id":42}}),
            json!({"id":8,"pinned_message":{"id":5}}),
        ];
        let clear = |app: &mut App, through: i64| {
            let cleared = json!({"conversation":7,"action":"clear","through":through});
            let _ = app.event(chat_client::Event::Notification(
                "conversation_view".into(),
                cleared,
            ));
            app.data.conversations[0]["pinned_message"]["id"].as_i64()
        };
        assert_eq!(clear(&mut app, 41), Some(42));
        assert_eq!(clear(&mut app, 42), None);
        assert_eq!(app.data.conversations[1]["pinned_message"]["id"], 5);
    }

    #[test]
    fn returning_from_a_member_preserves_only_the_current_groups_scroll_position() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"kind":"group"}),
            json!({"id":8,"kind":"group"}),
        ];
        let _ = app.show(Dialog::Room(7));
        let _ = app.room_update(Event::Scrolled(7, 420.));
        let _ = app.show(Dialog::User(2));
        app.pop_dialog();
        assert_eq!(app.people.room.overview_y, 420.);
        app.pop_dialog();
        let _ = app.show(Dialog::Room(8));
        let _ = app.room_update(Event::Scrolled(7, 230.));
        assert_eq!(app.people.room.overview_y, 0.);
    }

    #[test]
    fn the_dialog_closes_with_its_group() {
        let mut app = App::default();
        app.data.conversations = vec![json!({"id":7,"kind":"group","username":"研发"})];
        let _ = app.show(Dialog::Room(7));
        assert_eq!(app.dialog(), Some(&Dialog::Room(7)));
        app.data.conversations.clear();
        app.room_changed();
        assert!(app.in_chat());
    }
}
