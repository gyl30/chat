use super::*;
use iced::widget::column;
use std::time::Duration;

#[derive(Default)]
pub(crate) struct QuickSearch {
    hits: Vec<Value>,
    before: Option<i64>,
    phase: Phase,
    current: Option<Target>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Ready,
    Waiting(Instant),
    Loading(Instant),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Room(i64),
    Contact(i64),
    Message(i64, i64),
}

impl Target {
    fn widget(self) -> Id {
        match self {
            Self::Room(id) => room_id(id),
            Self::Contact(id) => format!("contact-{id}").into(),
            Self::Message(room, id) => format!("hit-{room}-{id}").into(),
        }
    }

    fn action(self) -> Action {
        match self {
            Self::Room(id) => Action::Open(id, None),
            Self::Contact(id) => Action::Call("open_direct_conversation", json!({"user":id})),
            Self::Message(room, id) => Action::Quick(QuickAction::Locate(room, id)),
        }
    }
}

enum ResultRow<'a> {
    Room(&'a Value),
    Contact(&'a Value),
    Message(&'a Value),
}

impl ResultRow<'_> {
    fn target(&self) -> Target {
        match self {
            Self::Room(v) => Target::Room(number(&v["id"])),
            Self::Contact(v) => Target::Contact(number(&v["id"])),
            Self::Message(v) => Target::Message(number(&v["conversation"]), number(&v["id"])),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum QuickAction {
    Start(Instant),
    Loaded(Instant, Result<Value, String>),
    More,
    Locate(i64, i64),
    Arrow(bool),
    Select(bool),
    ClearScope,
}

impl QuickSearch {
    pub(crate) fn invalidated(&self, scope: Option<i64>, event: &Event) -> bool {
        let Event::Notification(method, p) = event else {
            return matches!(event, Event::Online(_) | Event::Offline);
        };
        let room = number(&p["conversation"]);
        if scope.is_some_and(|id| id != room) {
            return false;
        }
        let message = match method.as_str() {
            "message_updated" => p["id"].as_i64(),
            "conversation" if p["removed"] == true => None,
            "conversation_view" if p["action"] == "clear" => None,
            _ => return false,
        };
        matches!(self.phase, Phase::Loading(_))
            || self
                .hits
                .iter()
                .any(|hit| hit["conversation"] == room && message.is_none_or(|m| hit["id"] == m))
    }

    fn loaded(&mut self, request: Instant, result: Result<Value, String>) {
        if !matches!(self.phase, Phase::Loading(id) if id == request) {
            return;
        }
        match result {
            Ok(page) => {
                self.before = page["next_before"].as_i64().filter(|id| *id > 0);
                self.hits.extend_from_slice(items(&page["messages"]));
                self.phase = Phase::Ready;
            }
            Err(reason) => self.phase = Phase::Failed(reason),
        }
    }

    fn step(
        &self,
        entries: &[ResultRow<'_>],
        previous: bool,
        messages_only: bool,
    ) -> Option<Target> {
        let position = entries
            .iter()
            .position(|entry| Some(entry.target()) == self.current);
        let matches = |row: &&ResultRow<'_>| !messages_only || matches!(row, ResultRow::Message(_));
        let next = if previous {
            entries[..position?].iter().rev().find(matches)
        } else {
            entries[position.map_or(0, |i| i + 1)..]
                .iter()
                .find(matches)
        }?
        .target();
        Some(next)
    }

    pub(super) fn highlights(&self, room: i64) -> bool {
        self.current == Some(Target::Room(room))
    }
}

impl App {
    fn quick_rows(&self) -> Vec<ResultRow<'_>> {
        let mut entries = Vec::new();
        if self.quick_scope.is_none() {
            entries.extend(
                self.folders(None)
                    .flat_map(|(_, rows)| rows.into_iter().map(ResultRow::Room)),
            );
            if self.connected {
                let filter = chat_client::RoomFilter::new(&self.form.filter);
                let visible: BTreeSet<_> = self
                    .data
                    .conversations
                    .iter()
                    .filter(|room| room["hidden"] != true)
                    .filter_map(|room| room["user"].as_i64())
                    .collect();
                entries.extend(
                    items(&self.data.contacts["users"])
                        .iter()
                        .filter(|user| {
                            !visible.contains(&number(&user["id"]))
                                && filter.matches(&[
                                    name(user),
                                    string(&user["username"]),
                                    string(&user["nickname"]),
                                ])
                        })
                        .map(ResultRow::Contact),
                );
            }
        }
        entries.extend(self.quick.hits.iter().map(ResultRow::Message));
        entries
    }

    pub(super) fn quick_list(
        &self,
        timestamp: i64,
    ) -> (iced::widget::Column<'_, Action>, Option<Action>) {
        let mut list = column![];
        let entries = self.quick_rows();
        let selected = self.quick.current;
        let submit = entries
            .iter()
            .find(|entry| Some(entry.target()) == selected)
            .or_else(|| entries.first())
            .map(|entry| entry.target().action());
        let mut heading = false;
        for entry in entries {
            let target = entry.target();
            let body: Ui<'_> = match entry {
                ResultRow::Room(room) => {
                    list = list.push(self.conversation_row(room, timestamp));
                    continue;
                }
                ResultRow::Contact(user) => text(name(user)).size(15).into(),
                ResultRow::Message(hit) => {
                    if !heading {
                        list = list.push(container(hint("聊天记录")).padding(10));
                        heading = true;
                    }
                    let title = string(&hit["title"]);
                    let sender = string(&hit["username"]);
                    let label = if title == sender || sender.is_empty() {
                        title.to_owned()
                    } else {
                        format!("{title} · {sender}")
                    };
                    let stamp = date(&hit["timestamp"], "%m/%d %H:%M");
                    let snippet = string(&hit["snippet"]).replace(['\r', '\n'], " ");
                    column![
                        hint(format!("{}　{stamp}", clipped_preview(&label, 9))),
                        text(clipped_preview(&snippet, 30)).size(14),
                    ]
                    .spacing(3)
                    .into()
                }
            };
            let active = Some(target) == selected;
            list = list.push(
                container(
                    button(body)
                        .padding([8, 14])
                        .width(Fill)
                        .style(move |theme, status| {
                            let mut style = button::text(theme, status);
                            if active {
                                style.background = Some(active_bg(theme).into());
                            } else if status == button::Status::Hovered {
                                style.background =
                                    Some(rgb(skin(theme).colors.canvas_hover).into());
                            }
                            style.text_color = theme.palette().text;
                            style
                        })
                        .on_press(target.action()),
                )
                .id(target.widget()),
            );
        }
        let more = Action::Quick(QuickAction::More);
        let footer = match &self.quick.phase {
            _ if !self.connected => Some(hint("重连后可搜索聊天记录")),
            Phase::Waiting(_) | Phase::Loading(_) => Some(hint("搜索中…")),
            Phase::Failed(reason) => Some(column![hint(reason), link("重试", more)].into()),
            Phase::Ready if self.quick.before.is_some() => Some(link("加载更多", more)),
            Phase::Ready if self.quick.hits.is_empty() => Some(hint("没有匹配的消息")),
            Phase::Ready => None,
        };
        if let Some(footer) = footer {
            list = list.push(container(footer).padding(10));
        }
        (list, submit)
    }

    pub(crate) fn step_quick(&mut self, previous: bool, messages_only: bool) -> Task<Action> {
        if self.form.filter.trim().is_empty() {
            return Task::none();
        }
        let next = self.quick.step(&self.quick_rows(), previous, messages_only);
        if let Some(target) = next {
            self.quick.current = Some(target);
            let scroll = locate(target.widget(), None);
            if let Target::Message(room, message) = target
                && messages_only
            {
                return Task::batch([scroll, self.open(room, Some(message))]);
            }
            return scroll;
        }
        if !previous && self.quick.before.is_some() {
            return self.quick_update(QuickAction::More);
        }
        Task::none()
    }

    pub(crate) fn restart_quick(&mut self) -> Task<Action> {
        self.quick = QuickSearch::default();
        if !self.connected || self.form.filter.trim().is_empty() {
            return Task::none();
        }
        let request = Instant::now();
        self.quick.phase = Phase::Waiting(request);
        Task::perform(
            async { tokio::time::sleep(Duration::from_millis(250)).await },
            move |_| Action::Quick(QuickAction::Start(request)),
        )
    }

    pub(crate) fn quick_update(&mut self, action: QuickAction) -> Task<Action> {
        match action {
            QuickAction::Arrow(previous) => {
                if self.form.filter.trim().is_empty() {
                    return Task::none();
                }
                return operation::is_focused("quick-search").then(move |focused| {
                    if focused {
                        Task::done(Action::Quick(QuickAction::Select(previous)))
                    } else {
                        Task::none()
                    }
                });
            }
            QuickAction::Select(previous) => return self.step_quick(previous, false),
            QuickAction::ClearScope => {
                self.quick_scope = None;
                return Task::batch([self.restart_quick(), operation::focus("quick-search")]);
            }
            QuickAction::Locate(room, message) => {
                self.quick.current = Some(Target::Message(room, message));
                return self.open(room, Some(message));
            }
            QuickAction::Loaded(id, result) => {
                self.quick.loaded(id, result);
                return Task::none();
            }
            QuickAction::Start(id) if matches!(self.quick.phase, Phase::Waiting(current) if current == id) =>
                {}
            QuickAction::More if matches!(self.quick.phase, Phase::Ready | Phase::Failed(_)) => {}
            _ => return Task::none(),
        }
        let query = self.form.filter.trim();
        if !self.connected || query.is_empty() {
            return Task::none();
        }
        let mut params = json!({"query": query});
        if let Some(scope) = self.quick_scope {
            params["conversation"] = scope.into();
        }
        if let Some(before) = self.quick.before {
            params["before"] = before.into();
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        if !self.submit(Command::Request("search_all_messages", params, tx)) {
            self.quick.phase = Phase::Failed(self.message().into());
            return Task::none();
        }
        let request = Instant::now();
        self.quick.phase = Phase::Loading(request);
        Task::perform(
            async move { rx.await.unwrap_or_else(|_| Err("搜索中断".into())) },
            move |result| Action::Quick(QuickAction::Loaded(request, result)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_limits_navigation_and_escape_clears_query_then_scope() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.data.conversations = vec![json!({"id":7,"kind":"group","username":"工作群"})];
        app.timeline.id = 7;
        let _ = app.update(Action::Search(true));
        assert_eq!(app.quick_scope, Some(7));
        let _ = app.update(Action::Input(Field::Filter, "工作".into()));
        app.quick.hits = vec![
            json!({"conversation":7,"id":21}),
            json!({"conversation":7,"id":18}),
        ];
        let _ = app.update(Action::NextHit(true));
        assert_eq!(app.timeline.anchor, None);
        let _ = app.step_quick(false, false);
        assert_eq!(app.quick.current, Some(Target::Message(7, 21)));
        let _ = app.step_quick(false, true);
        assert_eq!(app.timeline.anchor, Some(18));
        let _ = app.step_quick(true, true);
        assert_eq!(app.timeline.anchor, Some(21));
        let _ = app.update(Action::Escape);
        assert_eq!(app.quick_scope, Some(7));
        assert!(app.form.filter.is_empty());
        assert!(app.quick.hits.is_empty());
        let _ = app.update(Action::Escape);
        assert_eq!(app.quick_scope, None);
    }

    #[test]
    fn scoped_hits_survive_other_chats_and_removal_preserves_the_query() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.timeline.id = 7;
        let _ = app.update(Action::Search(true));
        let _ = app.update(Action::Input(Field::Filter, "项目".into()));
        app.quick.hits = vec![json!({"conversation":7,"id":32})];
        let notice = |method: &str, v| Action::Events(vec![Event::Notification(method.into(), v)]);
        let _ = app.update(notice(
            "message_updated",
            json!({"conversation":8,"id":5,"deleted":true}),
        ));
        let _ = app.update(Action::NextHit(false));
        assert_eq!(app.timeline.anchor, Some(32));
        let _ = app.update(notice(
            "conversation",
            json!({"conversation":7,"removed":true}),
        ));
        assert!(app.quick_scope.is_none());
        assert_eq!(app.form.filter, "项目");
        assert!(app.quick.hits.is_empty());
    }

    #[test]
    fn arrow_navigation_includes_directory_but_find_next_only_visits_messages() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.form.filter = "项目".into();
        app.data.conversations = vec![json!({"id":1,"kind":"group","username":"项目群"})];
        app.data.contacts = json!({"users":[{"id":8,"remark":"项目负责人"}]});
        app.quick.hits = vec![json!({"conversation":2,"id":9})];
        for item in [Target::Room(1), Target::Contact(8), Target::Message(2, 9)] {
            let _ = app.step_quick(false, false);
            assert_eq!(app.quick.current, Some(item));
        }
        let _ = app.step_quick(true, false);
        assert_eq!(app.quick.current, Some(Target::Contact(8)));
        app.quick.current = None;
        let _ = app.step_quick(false, true);
        assert_eq!(app.timeline.id, 2);
        assert_eq!(app.timeline.anchor, Some(9));
        assert_eq!(app.form.filter, "项目");
    }

    #[test]
    fn late_and_failed_pages_preserve_the_current_search_and_its_cursor() {
        let old = Instant::now();
        let current = old + Duration::from_millis(300);
        let mut search = QuickSearch {
            phase: Phase::Loading(current),
            ..QuickSearch::default()
        };
        let page = |id| Ok(json!({"messages":[{"id":id}],"next_before":id}));
        search.loaded(old, page(42));
        assert!(search.hits.is_empty());
        search.loaded(current, page(39));
        search.phase = Phase::Loading(current + Duration::from_secs(1));
        search.loaded(current + Duration::from_secs(1), Err("离线".into()));
        assert_eq!(search.before, Some(39));
        assert_eq!(search.hits, [json!({"id":39})]);
        let retry = current + Duration::from_secs(2);
        search.phase = Phase::Loading(retry);
        search.loaded(retry, Ok(json!({"messages":[{"id":25}]})));
        assert_eq!(search.hits, [json!({"id":39}), json!({"id":25})]);
        assert_eq!(search.before, None);
    }
}
