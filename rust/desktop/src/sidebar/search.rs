//! 侧栏搜索：好友、群聊和频道来自本地，聊天记录来自服务端。
use super::*;
use iced::widget::column;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(220);
const AVATAR: u16 = 32;
const LETTER: f32 = 14.;
const LEFT: f32 = 10.;
const TEXT_LEFT: f32 = 52.;
const CLOSE_ICON: u16 = 16;

#[derive(Default)]
pub(crate) struct Search {
    pub(crate) query: String,
    /// 只搜索这个会话。
    pub(crate) scope: Option<i64>,
    hits: Vec<Value>,
    before: Option<i64>,
    phase: Phase,
    pub(super) current: Option<Target>,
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
pub(crate) enum Target {
    Contact(i64),
    Room(i64),
    Message(i64, i64),
}

impl Target {
    fn id(self) -> String {
        match self {
            Self::Contact(id) => format!("contact-{id}"),
            Self::Room(id) => format!("result-{id}"),
            Self::Message(room, id) => format!("hit-{room}-{id}"),
        }
    }
}

enum ResultRow<'a> {
    Heading(&'static str),
    Contact(&'a Value),
    Room(&'a Value),
    Message(&'a Value),
}

impl ResultRow<'_> {
    fn target(&self) -> Option<Target> {
        Some(match self {
            Self::Heading(_) => return None,
            Self::Contact(v) => Target::Contact(number(&v["id"])),
            Self::Room(v) => Target::Room(number(&v["id"])),
            Self::Message(v) => Target::Message(number(&v["conversation"]), number(&v["id"])),
        })
    }
}

/// 在搜索结果的空白处居中显示加载指示。
pub(super) fn centered(content: Ui<'_>) -> Ui<'_> {
    use iced::FillPortion;
    column![
        space::vertical().height(FillPortion(2)),
        content,
        space::vertical().height(FillPortion(3))
    ]
    .width(Fill)
    .height(Fill)
    .align_x(Center)
    .into()
}

impl Search {
    pub(super) fn active(&self) -> bool {
        self.scope.is_some() || !self.query.trim().is_empty()
    }

    /// 让结果跟随消息和会话的变化，返回是否需要重新搜索。
    pub(super) fn observe(&mut self, event: &Event) -> bool {
        match event {
            Event::Online(_) | Event::Offline => true,
            Event::Notification(method, p) => {
                let room = number(&p["conversation"]);
                match method.as_str() {
                    "message_updated" => self.message_changed(room, p),
                    "conversation" if p["removed"] == true => {
                        if self.scope == Some(room) {
                            self.scope = None;
                            return true;
                        }
                        self.drop_hits(room, i64::MAX)
                    }
                    "conversation_view" if p["action"] == "clear" => {
                        self.drop_hits(room, number(&p["through"]))
                    }
                    _ => false,
                }
            }
            Event::Reply {
                method,
                params,
                result,
            } => {
                let room = number(&params["conversation"]);
                match *method {
                    "edit_message" | "delete_message" => self.message_changed(room, result),
                    "clear_history" => self.drop_hits(room, number(&params["through"])),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn message_changed(&mut self, room: i64, message: &Value) -> bool {
        if matches!(self.phase, Phase::Loading(_)) {
            return true;
        }
        let query = self.query.trim();
        let Some(index) = self
            .hits
            .iter()
            .position(|hit| hit["conversation"] == room && hit["id"] == message["id"])
        else {
            return false;
        };
        let attachment = message["attachment"].is_object();
        let excerpt = excerpt::around_match(string(&message["text"]), query);
        if message["deleted"] == true || (!attachment && excerpt.is_none()) {
            self.hits.remove(index);
        } else if let Some(text) = excerpt.filter(|_| !attachment) {
            self.hits[index]["snippet"] = text.into();
        }
        false
    }

    fn drop_hits(&mut self, room: i64, through: i64) -> bool {
        if matches!(self.phase, Phase::Loading(_)) {
            return true;
        }
        self.hits
            .retain(|hit| hit["conversation"] != room || number(&hit["id"]) > through);
        false
    }

    fn loaded(&mut self, request: Instant, result: Result<Value, String>) -> bool {
        if !matches!(self.phase, Phase::Loading(id) if id == request) {
            return false;
        }
        match result {
            Ok(page) => {
                self.before = page["next_before"].as_i64().filter(|id| *id > 0);
                self.hits.extend_from_slice(items(&page["messages"]));
                self.phase = Phase::Ready;
            }
            Err(reason) => self.phase = Phase::Failed(reason),
        }
        true
    }
}

impl App {
    fn result_rows(&self) -> Vec<ResultRow<'_>> {
        let search = &self.sidebar.search;
        let query = search.query.trim();
        let mut rows = Vec::new();
        if search.scope.is_none() && !query.is_empty() {
            let mut contacts: Vec<&Value> = items(&self.data.contacts["users"])
                .iter()
                .filter(|user| {
                    ["username", "nickname", "remark"]
                        .iter()
                        .any(|field| excerpt::contains(string(&user[field]), query))
                })
                .collect();
            contacts.sort_by(|a, b| chat_client::natural_compare(name(a), name(b)));
            if !contacts.is_empty() {
                rows.push(ResultRow::Heading("好友"));
                rows.extend(contacts.into_iter().map(ResultRow::Contact));
            }
            let mut rooms = self
                .data
                .conversations
                .iter()
                .filter(|room| {
                    room["kind"] != "direct" && excerpt::contains(string(&room["username"]), query)
                })
                .peekable();
            if rooms.peek().is_some() {
                rows.push(ResultRow::Heading("群聊和频道"));
                rows.extend(rooms.map(ResultRow::Room));
            }
            if !search.hits.is_empty() {
                rows.push(ResultRow::Heading("聊天记录"));
            }
        }
        rows.extend(search.hits.iter().map(ResultRow::Message));
        rows
    }

    fn targets(&self) -> Vec<Target> {
        self.result_rows()
            .iter()
            .filter_map(ResultRow::target)
            .collect()
    }

    pub(super) fn open_first_result(&mut self) -> Task<Action> {
        match self.targets().first() {
            Some(&target) => self.choose_result(target),
            None => Task::none(),
        }
    }

    pub(super) fn enter_results(&mut self) -> Task<Action> {
        let Some(&first) = self.targets().first() else {
            return Task::none();
        };
        self.sidebar.search.current = Some(first);
        operation::focus(LIST).chain(reveal::scroll_to(RESULTS, first.id()))
    }

    pub(super) fn step_result(&mut self, step: Step) -> Task<Action> {
        let targets = self.targets();
        let current = self.sidebar.search.current;
        let from = targets.iter().position(|&row| Some(row) == current);
        let Some(next) = stepped(from, targets.len(), step, self.page_rows(55.)) else {
            return Task::none();
        };
        self.sidebar.search.current = Some(targets[next]);
        reveal::scroll_to(RESULTS, targets[next].id())
    }

    pub(super) fn choose_result(&mut self, target: Target) -> Task<Action> {
        match target {
            Target::Contact(user) => {
                if !self.connected {
                    return Task::none();
                }
                self.sidebar.search.query.clear();
                self.call("open_direct_conversation", json!({"user":user}));
                self.restart_search()
            }
            Target::Room(room) => {
                self.sidebar.search.query.clear();
                Task::batch([self.restart_search(), self.open(room, None)])
            }
            Target::Message(room, message) => {
                self.sidebar.search.current = Some(target);
                if find(&self.data.conversations, room).is_null() {
                    self.fail("这条消息所在的会话已不可用");
                    return Task::none();
                }
                self.open(room, Some(message))
            }
        }
    }

    /// F3 和 Shift+F3 只在消息之间移动，到末尾时加载下一页。
    pub(crate) fn step_hit(&mut self, previous: bool) -> Task<Action> {
        if !self.sidebar.search.active() {
            return Task::none();
        }
        let targets = self.targets();
        let current = self.sidebar.search.current;
        let from = targets.iter().position(|&row| Some(row) == current);
        let message = |target: &&Target| matches!(target, Target::Message(..));
        let next = if previous {
            targets[..from.unwrap_or(0)].iter().rev().find(message)
        } else {
            targets[from.map_or(0, |at| at + 1)..].iter().find(message)
        };
        match next {
            Some(&target) => {
                let scroll = reveal::scroll_to(RESULTS, target.id());
                Task::batch([scroll, self.choose_result(target)])
            }
            None if !previous => self.search_more(),
            None => Task::none(),
        }
    }

    pub(super) fn restart_search(&mut self) -> Task<Action> {
        let search = &mut self.sidebar.search;
        search.hits.clear();
        search.before = None;
        search.current = None;
        search.phase = Phase::Ready;
        if !self.connected || search.query.trim().is_empty() {
            return Task::none();
        }
        let started = Instant::now();
        search.phase = Phase::Waiting(started);
        Task::future(async move {
            tokio::time::sleep(DEBOUNCE).await;
            Action::Sidebar(SidebarAction::Search(started))
        })
    }

    pub(super) fn search_started(&mut self, started: Instant) -> Task<Action> {
        if matches!(self.sidebar.search.phase, Phase::Waiting(at) if at == started) {
            self.fetch_hits()
        } else {
            Task::none()
        }
    }

    pub(super) fn search_more(&mut self) -> Task<Action> {
        let search = &self.sidebar.search;
        let idle = matches!(search.phase, Phase::Ready | Phase::Failed(_));
        if idle && search.before.is_some() && self.connected {
            self.fetch_hits()
        } else {
            Task::none()
        }
    }

    fn fetch_hits(&mut self) -> Task<Action> {
        let search = &mut self.sidebar.search;
        let mut params = json!({"query": search.query.trim()});
        if let Some(scope) = search.scope {
            params["conversation"] = scope.into();
        }
        if let Some(before) = search.before {
            params["before"] = before.into();
        }
        let started = Instant::now();
        search.phase = Phase::Loading(started);
        self.request("search_all_messages", params, move |result| {
            Action::Sidebar(SidebarAction::Loaded(started, result))
        })
    }

    pub(super) fn search_loaded(
        &mut self,
        started: Instant,
        result: Result<Value, String>,
    ) -> Task<Action> {
        let complete = result.is_ok();
        if self.sidebar.search.loaded(started, result) && complete {
            reveal::load_if_short()
        } else {
            Task::none()
        }
    }

    pub(super) fn search_results(&self) -> Ui<'_> {
        let kit = self.kit();
        let search = &self.sidebar.search;
        let rows = self.result_rows();
        let query = search.query.trim();
        let problem = match &search.phase {
            _ if !self.connected => "连接已断开，暂时无法搜索聊天记录",
            Phase::Failed(reason) => reason.as_str(),
            _ => "",
        };
        let glass = Some(icon!("search"));
        let mut footer = None;
        let body = if query.is_empty() {
            kit.empty_state(glass, "输入关键词搜索这个会话的消息", "", Vec::new())
        } else if !rows.is_empty() {
            if !problem.is_empty() {
                footer =
                    Some(container(kit.text(problem, Size::Body).align_x(Center)).center_x(Fill));
            }
            let list = rows.into_iter().map(|row| self.result_row(row));
            kit.scroll(column(list).width(Fill))
                .id(RESULTS)
                .on_scroll(|place| {
                    let ended = place.above > 0. && place.below <= 1.;
                    Action::Sidebar(SidebarAction::ScrolledToEnd(ended))
                })
                .height(Fill)
                .into()
        } else if !problem.is_empty() {
            kit.empty_state(None, problem, "", Vec::new())
        } else if matches!(search.phase, Phase::Waiting(_) | Phase::Loading(_)) {
            centered(kit.loading("正在搜索…"))
        } else {
            kit.empty_state(glass, "未找到相关结果", "试试其他关键词", Vec::new())
        };
        let panel = rgb(kit.colors().panel);
        let content = column![]
            .push(search.scope.map(|scope| self.scope_bar(scope)))
            .push(self.list_area(container(body).width(Fill).height(Fill)))
            .push(footer)
            .padding(margins(kit.metrics().sidebar.search_margins));
        container(content)
            .style(move |_| container::background(panel))
            .into()
    }

    fn scope_bar(&self, scope: i64) -> Ui<'_> {
        let kit = self.kit();
        let title = string(&find(&self.data.conversations, scope)["username"]);
        let label = kit
            .secondary(format!("在「{title}」中搜索"), Size::Meta)
            .wrapping(iced::widget::text::Wrapping::None);
        row![
            container(label).width(Fill).clip(true),
            kit.tool(
                icon!("close"),
                CLOSE_ICON + 8,
                CLOSE_ICON,
                Look::Close,
                "退出会话内搜索",
                Some(Action::Sidebar(SidebarAction::LeaveScope)),
            )
        ]
        .align_y(Center)
        .padding(margins(kit.metrics().sidebar.search_scope_margins))
        .into()
    }

    fn result_row<'a>(&'a self, row: ResultRow<'a>) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let width = f32::from(kit.metrics().sidebar.width);
        let Some(target) = row.target() else {
            let ResultRow::Heading(label) = row else {
                unreachable!()
            };
            let label = kit.semibold(label, Size::Meta).color(rgb(c.text_secondary));
            return container(label)
                .center_y(30)
                .padding(Padding::ZERO.left(12))
                .into();
        };
        let directory = |title: &str, avatar: Ui<'a>| -> (Ui<'a>, f32) {
            let text = self.excerpt(title, width - TEXT_LEFT - LEFT);
            let text = container(text).padding(Padding::ZERO.bottom(2));
            let line = row![avatar, text]
                .spacing(TEXT_LEFT - LEFT - f32::from(AVATAR) - 1.)
                .align_y(Center);
            (
                container(line)
                    .center_y(Fill)
                    .padding(Padding::ZERO.left(LEFT))
                    .into(),
                44.,
            )
        };
        let (content, height) = match row {
            ResultRow::Contact(user) => directory(
                name(user),
                self.result_avatar(name(user), number(&user["id"])),
            ),
            ResultRow::Room(room) => {
                let title = string(&room["username"]);
                let id = number(&room["id"]);
                let picture =
                    (room["kind"] == "group").then_some(chat_client::media::Avatar::Group(id));
                let avatar = self.portrait(title, picture, Some(id), AVATAR, Some(LETTER));
                directory(title, avatar)
            }
            ResultRow::Message(hit) => (self.hit(hit, width), 55.),
            ResultRow::Heading(_) => unreachable!(),
        };
        let selected = self.sidebar.search.current == Some(target);
        press(content)
            .id(target.id())
            .width(Fill)
            .height(height)
            .skip_focus()
            .on_press(Action::Sidebar(SidebarAction::Choose(target)))
            .paint(move |status, _| kit::Face {
                background: if selected || status == kit::Status::Pressed {
                    Some(rgb(c.selected).into())
                } else {
                    (status == kit::Status::Hovered).then(|| rgb(c.canvas_hover).into())
                },
                ..kit::Face::default()
            })
            .into()
    }

    fn result_avatar(&self, name: &str, user: i64) -> Ui<'_> {
        let picture = Some(chat_client::media::Avatar::User(user));
        self.portrait(name, picture, Some(user), AVATAR, Some(LETTER))
    }

    fn hit(&self, hit: &Value, width: f32) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sender = string(&hit["username"]);
        let title = match string(&hit["title"]) {
            title if title.is_empty() || self.sidebar.search.scope.is_some() => sender,
            title => title,
        };
        let room = width - TEXT_LEFT - 12.;
        let time = excerpt::time(number(&hit["timestamp"]));
        let time_width = kit.width(&time, Size::Small, kit.regular_font()).ceil();
        let title = kit.elide(
            title,
            Size::Body,
            kit.semibold_font(),
            room - time_width - 10.,
        );
        let top = row![
            kit.semibold(title, Size::Body)
                .color(rgb(c.text))
                .width(Fill),
            kit.muted(time, Size::Small)
        ]
        .align_y(Center);
        let labels = column![
            container(top).center_y(19),
            space::vertical().height(2),
            self.excerpt(string(&hit["snippet"]), room)
        ]
        .width(room);
        row![
            container(self.result_avatar(sender, number(&hit["from"])))
                .padding(Padding::ZERO.top(9)),
            container(labels).padding(Padding::ZERO.top(8))
        ]
        .spacing(TEXT_LEFT - LEFT - f32::from(AVATAR))
        .padding(Padding::ZERO.left(LEFT))
        .into()
    }

    /// 单行摘要，匹配的文字用链接色加下划线。
    fn excerpt(&self, text: &str, room: f32) -> Ui<'static> {
        use iced::widget::{rich_text, span, text::LineHeight, text::Wrapping};
        let kit = self.kit();
        let c = kit.colors();
        let font = kit.regular_font();
        let query = excerpt::simplified(&self.sidebar.search.query);
        let text = excerpt::near_match(excerpt::simplified(text), &query, room, |part| {
            kit.width(part, Size::Body, font)
        });
        let shown = kit.elide(&text, Size::Body, font, room);
        let spans: Vec<iced::widget::text::Span<'static, ()>> = excerpt::pieces(&shown, &query)
            .into_iter()
            .map(|(part, matched)| {
                span(part)
                    .color(rgb(if matched { c.link } else { c.text }))
                    .underline(matched)
            })
            .collect();
        rich_text(spans)
            .font(font)
            .size(kit.px(Size::Body))
            .line_height(LineHeight::Absolute(kit.line(Size::Body).into()))
            .wrapping(Wrapping::None)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searching(query: &str) -> App {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.sidebar.search.query = query.into();
        app
    }

    #[test]
    fn scope_limits_navigation_and_escape_clears_query_then_scope() {
        let mut app = searching("");
        app.data.conversations = vec![json!({"id":7,"kind":"group","username":"工作群"})];
        app.timeline.id = 7;
        let _ = app.update(Action::Search(true));
        let _ = app.update(Action::Sidebar(SidebarAction::Typing(true)));
        let _ = app.update(Action::Sidebar(SidebarAction::Query("工作".into())));
        app.sidebar.search.hits = vec![
            json!({"conversation":7,"id":21}),
            json!({"conversation":7,"id":18}),
        ];
        assert_eq!(
            app.targets(),
            [Target::Message(7, 21), Target::Message(7, 18)]
        );
        let _ = app.update(Action::NextHit(true));
        assert_eq!(app.timeline.anchor, None);
        let _ = app.update(Action::NextHit(false));
        let _ = app.update(Action::NextHit(false));
        assert_eq!(app.timeline.anchor, Some(18));
        let _ = app.update(Action::NextHit(true));
        assert_eq!(app.timeline.anchor, Some(21));
        let _ = app.update(Action::Escape);
        assert_eq!(app.sidebar.search.scope, Some(7));
        assert!(app.sidebar.search.query.is_empty() && app.sidebar.search.hits.is_empty());
        let _ = app.update(Action::Escape);
        assert!(!app.sidebar.search.active());
        assert_eq!(app.timeline.id, 7);
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 0);
    }

    #[test]
    fn hits_follow_edits_deletions_and_removed_rooms() {
        let mut app = searching("项目");
        app.sidebar.search.scope = Some(7);
        app.sidebar.search.hits = vec![
            json!({"conversation":7,"id":32,"snippet":"项目一"}),
            json!({"conversation":7,"id":30,"snippet":"项目二"}),
        ];
        let notice = |method: &str, v| Action::Events(vec![Event::Notification(method.into(), v)]);
        let _ = app.update(notice(
            "message_updated",
            json!({"conversation":8,"id":32,"deleted":true}),
        ));
        assert_eq!(app.sidebar.search.hits.len(), 2);
        let _ = app.update(notice(
            "message_updated",
            json!({"conversation":7,"id":32,"text":"新项目"}),
        ));
        assert_eq!(app.sidebar.search.hits[0]["snippet"], "新项目");
        let _ = app.update(notice(
            "message_updated",
            json!({"conversation":7,"id":32,"text":"改掉了"}),
        ));
        assert_eq!(app.targets(), [Target::Message(7, 30)]);
        let _ = app.update(notice(
            "conversation",
            json!({"conversation":7,"removed":true}),
        ));
        assert_eq!(app.sidebar.search.scope, None);
        assert_eq!(app.sidebar.search.query, "项目");
        assert!(app.sidebar.search.hits.is_empty());
    }

    #[test]
    fn results_list_friends_then_rooms_then_messages() {
        let mut app = searching("项目");
        app.data.conversations = vec![
            json!({"id":1,"kind":"group","username":"项目群","hidden":true}),
            json!({"id":2,"kind":"direct","username":"项目","user":8}),
            json!({"id":3,"kind":"channel","username":"公告","last":{"text":"项目"}}),
        ];
        app.data.contacts = json!({"users":[{"id":8,"remark":"乙","nickname":"项目负责人"}]});
        app.sidebar.search.hits = vec![json!({"conversation":2,"id":9})];
        let expected = [Target::Contact(8), Target::Room(1), Target::Message(2, 9)];
        assert_eq!(app.targets(), expected);
        for target in expected {
            let _ = app.step_result(Step::Down);
            assert_eq!(app.sidebar.search.current, Some(target));
        }
        let _ = app.step_result(Step::Up);
        assert_eq!(app.sidebar.search.current, Some(Target::Room(1)));
        let _ = app.update(Action::NextHit(false));
        assert_eq!(app.timeline.anchor, Some(9));
        assert_eq!(app.sidebar.search.query, "项目");
        let _ = app.choose_result(Target::Room(1));
        assert_eq!(app.timeline.id, 1);
        assert!(app.sidebar.search.query.is_empty());
    }

    #[test]
    fn late_and_failed_pages_preserve_the_current_search_and_its_cursor() {
        let old = Instant::now();
        let current = old + Duration::from_millis(300);
        let mut search = Search {
            phase: Phase::Loading(current),
            ..Search::default()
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
