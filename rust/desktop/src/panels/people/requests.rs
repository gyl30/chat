use super::*;
use iced::widget::column;
use std::time::Duration;

/// 处理结果停留的时间，之后该行消失。
const LINGER: Duration = Duration::from_secs(4);
/// 距离末尾不到这个高度时加载下一页。
const LOAD_AHEAD: f32 = 48.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Waiting,
    Busy,
    Done(bool),
}

#[derive(Clone, Debug)]
struct Entry {
    user: Value,
    state: State,
}

impl Entry {
    fn id(&self) -> i64 {
        number(&self.user["id"])
    }

    fn resolved(&self) -> bool {
        matches!(self.state, State::Done(_))
    }
}

/// 一个群的入群申请。
#[derive(Debug, Default)]
struct Section {
    room: i64,
    /// 会话信息中的申请数量，变化时重新加载。
    count: i64,
    entries: Vec<Entry>,
    next: i64,
    loading: bool,
    error: String,
}

/// 入群申请弹窗，或群资料中的入群申请页。
#[derive(Default)]
pub(crate) struct Requests {
    above: std::cell::Cell<f32>,
    /// 只显示这一个群，None 表示我管理的所有群。
    room: Option<i64>,
    sections: Vec<Section>,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Loaded {
        room: i64,
        before: i64,
        result: Answer,
    },
    Respond(i64, i64, bool),
    Responded(i64, i64, bool, Result<(), String>),
    Expire(i64, i64),
    Scrolled(f32),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Requests(event).into()
    }
}

impl Section {
    fn receive(&mut self, before: i64, result: Answer) {
        if before != 0 && before != self.next {
            return;
        }
        self.loading = false;
        let page = match result {
            Ok(page) => page,
            Err(reason) => {
                self.error = reason;
                return;
            }
        };
        self.error.clear();
        self.next = number(&page["next"]);
        let previous = if before == 0 {
            std::mem::take(&mut self.entries)
        } else {
            Vec::new()
        };
        for request in items(&page["requests"]) {
            let user = &request["applicant"];
            if self
                .entries
                .iter()
                .any(|entry| entry.user["id"] == user["id"])
            {
                continue;
            }
            let state = previous
                .iter()
                .find(|entry| entry.user["id"] == user["id"])
                .map(|entry| entry.state)
                .unwrap_or_default();
            self.entries.push(Entry {
                user: user.clone(),
                state,
            });
        }
        // 刚处理完的行留在原来的位置，等停留时间结束。
        for (index, entry) in previous.into_iter().enumerate() {
            if entry.resolved() && !self.entries.iter().any(|new| new.id() == entry.id()) {
                self.entries.insert(index.min(self.entries.len()), entry);
            }
        }
    }
}

impl Requests {
    fn section(&mut self, room: i64) -> Option<&mut Section> {
        self.sections.iter_mut().find(|part| part.room == room)
    }

    fn entry(&mut self, room: i64, user: i64) -> Option<&mut Entry> {
        self.section(room)?
            .entries
            .iter_mut()
            .find(|entry| entry.id() == user)
    }

    /// 入口上的数量，没有加载完时带加号。
    pub(super) fn count_label(&self) -> String {
        let part = self.sections.first();
        let count = part.map_or(0, |part| {
            part.entries
                .iter()
                .filter(|entry| !entry.resolved())
                .count()
        });
        match part {
            Some(part) if count > 0 => {
                let more = if part.next > 0 { "+" } else { "" };
                format!("入群申请 ({count}{more})")
            }
            _ => "入群申请".into(),
        }
    }
}

impl App {
    pub(super) fn open_requests(&mut self, room: Option<i64>) -> Task<Action> {
        self.people.requests = Requests {
            room,
            ..Requests::default()
        };
        self.requests_changed()
    }

    /// 需要显示的群和它们的申请数量。
    fn request_rooms(&self) -> Vec<(i64, i64)> {
        let state = &self.people.requests;
        self.groups("")
            .into_iter()
            .map(|room| (number(&room["id"]), room))
            .filter(|(id, room)| {
                number(&room["speech_role"]) > 0
                    && match state.room {
                        Some(only) => only == *id,
                        None => {
                            number(&room["join_requests"]) > 0
                                || state.sections.iter().any(|part| part.room == *id)
                        }
                    }
            })
            .map(|(id, room)| (id, number(&room["join_requests"])))
            .collect()
    }

    /// 群或申请数量变化后更新列表，并加载有变化的群。
    pub(super) fn requests_changed(&mut self) -> Task<Action> {
        let state = &self.people.requests;
        let shown = self.dialogs.iter().any(|dialog| {
            *dialog == Dialog::JoinRequests
                || state.room.is_some_and(|room| *dialog == Dialog::Room(room))
        });
        // 弹窗正在打开时还没有放入弹窗列表，此时内容是空的。
        if !shown && !state.sections.is_empty() {
            self.people.requests = Requests::default();
            return Task::none();
        }
        let rooms = self.request_rooms();
        let mut previous = std::mem::take(&mut self.people.requests.sections);
        let mut stale = Vec::new();
        for (room, count) in rooms {
            let known = previous.iter().position(|part| part.room == room);
            let mut part = known.map_or_else(
                || Section {
                    room,
                    count: -1,
                    ..Section::default()
                },
                |at| previous.swap_remove(at),
            );
            if part.count != count {
                part.count = count;
                stale.push(room);
            }
            self.people.requests.sections.push(part);
        }
        Task::batch(stale.into_iter().map(|room| self.load_requests(room, 0)))
    }

    fn load_requests(&mut self, room: i64, before: i64) -> Task<Action> {
        if !self.connected {
            return Task::none();
        }
        if let Some(part) = self.people.requests.section(room) {
            part.loading = true;
        }
        let mut params = json!({"conversation":room});
        if before > 0 {
            params["before"] = before.into();
        }
        self.ask("get_group_join_requests", params, move |result| {
            PeopleAction::Requests(Event::Loaded {
                room,
                before,
                result,
            })
        })
    }

    pub(super) fn requests_offline(&mut self) {
        for part in &mut self.people.requests.sections {
            part.loading = false;
            // 重新连接后按新的数量再加载一次。
            part.count = -1;
        }
    }

    pub(super) fn requests_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Loaded {
                room,
                before,
                result,
            } => {
                let Some(part) = self.people.requests.section(room) else {
                    return Task::none();
                };
                part.receive(before, result);
                let users: Vec<_> = part
                    .entries
                    .iter()
                    .map(|entry| {
                        let user = &entry.user;
                        json!({
                            "id":user["id"],
                            "avatar_revision":user["avatar"]["revision"],
                            "has_avatar":user["avatar"]["present"]
                        })
                    })
                    .collect();
                return self.observe_avatars(&users);
            }
            Event::Respond(room, user, accept) => {
                if let Some(entry) = self.people.requests.entry(room, user) {
                    entry.state = State::Busy;
                }
                return self.ask(
                    "respond_group_join_request",
                    json!({"conversation":room,"user":user,"accept":accept}),
                    move |result| {
                        PeopleAction::Requests(Event::Responded(
                            room,
                            user,
                            accept,
                            result.map(drop),
                        ))
                    },
                );
            }
            Event::Responded(room, user, accept, result) => {
                let state = if result.is_ok() {
                    State::Done(accept)
                } else {
                    State::Waiting
                };
                if let Some(entry) = self.people.requests.entry(room, user) {
                    entry.state = state;
                }
                if let Err(reason) = result {
                    self.fail(reason);
                    return Task::none();
                }
                return Task::perform(tokio::time::sleep(LINGER), move |()| {
                    Event::Expire(room, user).into()
                });
            }
            Event::Expire(room, user) => {
                if let Some(part) = self.people.requests.section(room) {
                    part.entries
                        .retain(|entry| entry.id() != user || !entry.resolved());
                }
            }
            Event::Scrolled(left) if left <= LOAD_AHEAD => {
                let ready = self
                    .people
                    .requests
                    .sections
                    .iter()
                    .find(|part| part.next > 0 && !part.loading)
                    .map(|part| (part.room, part.next));
                if let Some((room, next)) = ready {
                    return self.load_requests(room, next);
                }
            }
            Event::Scrolled(_) => {}
        }
        Task::none()
    }

    pub(super) fn requests_dialog(&self) -> Ui<'_> {
        self.kit().list_dialog(
            "入群申请",
            self.list_height(),
            self.requests_list(),
            Vec::new(),
        )
    }

    pub(super) fn requests_list(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().list;
        let sections = &self.people.requests.sections;
        if sections.iter().all(|part| part.entries.is_empty()) {
            if sections.iter().any(|part| part.loading) {
                return container(kit.loading("正在加载申请…")).center(Fill).into();
            }
            let error = sections
                .iter()
                .map(|part| part.error.as_str())
                .find(|error| !error.is_empty());
            return kit.empty_state(
                Some(icon!("groups")),
                error.unwrap_or("暂无待处理的入群申请"),
                if error.is_some() {
                    ""
                } else {
                    "新的申请会显示在这里"
                },
                Vec::new(),
            );
        }
        let mut list = column![].padding(margins(sizes.join_requests_margins));
        for part in sections.iter().filter(|part| !part.entries.is_empty()) {
            if self.people.requests.room.is_none() {
                let title = name(find(&self.data.conversations, part.room));
                let heading = kit
                    .semibold(title, Size::Meta)
                    .color(rgb(kit.colors().text_secondary));
                list = list
                    .push(container(heading).padding(margins(sizes.join_requests_heading_margins)));
            }
            for entry in &part.entries {
                list = list.push(self.request_row(part.room, entry));
            }
        }
        kit.scroll(list)
            .remember_y(&self.people.requests.above)
            .height(Fill)
            .on_scroll(|place| Event::Scrolled(place.below).into())
            .into()
    }

    fn request_row<'a>(&'a self, room: i64, entry: &'a Entry) -> Ui<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().list;
        let user = &entry.user;
        let id = entry.id();
        let avatar = if self.has_avatar(id, false) {
            self.avatar_sized(name(user), id, false, sizes.request_avatar)
        } else {
            self.initial_avatar(name(user), Some(id), sizes.request_avatar)
        };
        let labels = column![
            kit.semibold(name(user), Size::Body),
            kit.secondary(format!("@{}", string(&user["username"])), Size::Meta)
        ]
        .spacing(f32::from(sizes.request_text_spacing))
        .width(Fill)
        .clip(true);
        let mut content = row![avatar, labels]
            .spacing(f32::from(sizes.request_spacing))
            .align_y(Center);
        if let State::Done(accepted) = entry.state {
            let outcome = if accepted { "已通过" } else { "已拒绝" };
            content = content.push(kit.secondary(outcome, Size::Meta));
        } else {
            let enabled = self.connected && entry.state == State::Waiting;
            for (label, accept) in [("拒绝", false), ("通过", true)] {
                let action = Event::Respond(room, id, accept).into();
                content = content.push(kit.pill(label, accept, enabled.then_some(action)));
            }
        }
        press(content)
            .width(Fill)
            .padding(margins(sizes.request_margins))
            .on_press(Action::Show(Dialog::User(id)))
            .skip_focus()
            .look(kit, Look::Row)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(users: &[i64], next: i64) -> Answer {
        let requests: Vec<_> = users
            .iter()
            .map(|user| json!({"applicant":{"id":user}}))
            .collect();
        Ok(json!({"requests":requests,"next":next}))
    }

    fn ids(part: &Section) -> Vec<i64> {
        part.entries.iter().map(Entry::id).collect()
    }

    #[test]
    fn pages_are_appended_once_and_only_for_the_current_cursor() {
        let mut part = Section::default();
        part.receive(0, page(&[9, 8], 8));
        part.receive(7, page(&[1], 0));
        part.receive(8, page(&[8, 7], 0));
        assert_eq!(ids(&part), [9, 8, 7]);
        assert_eq!(part.next, 0);
    }

    #[test]
    fn a_resolved_row_keeps_its_place_until_it_expires() {
        let mut part = Section::default();
        part.receive(0, page(&[9, 8, 7], 0));
        part.entries[1].state = State::Done(true);
        part.entries[2].state = State::Busy;
        part.receive(0, page(&[10, 7], 0));
        assert_eq!(ids(&part), [10, 8, 7]);
        assert_eq!(part.entries[2].state, State::Busy);
        part.receive(0, page(&[], 0));
        assert_eq!(ids(&part), [8]);
    }

    #[test]
    fn the_entry_counts_only_waiting_requests() {
        let mut state = Requests::default();
        assert_eq!(state.count_label(), "入群申请");
        let mut part = Section::default();
        part.receive(0, page(&[9, 8, 7], 7));
        part.entries[0].state = State::Done(false);
        state.sections.push(part);
        assert_eq!(state.count_label(), "入群申请 (2+)");
    }
}
