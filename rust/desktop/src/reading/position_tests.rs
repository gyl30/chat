//! 用真实布局和滚动状态检查阅读位置，历史请求由内存中的消息应答。
use super::*;
use iced::{Font, Pixels, Renderer, Size, advanced::renderer::Headless, futures::StreamExt};
use iced_runtime::{
    task,
    user_interface::{Cache, UserInterface},
};
use tokio::sync::mpsc;

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

const ROOM: i64 = 7;
const ME: i64 = 1;

struct Screen {
    app: App,
    renderer: Renderer,
    cache: Cache,
    commands: mpsc::Receiver<Command>,
    history: Vec<Value>,
    requests: Vec<Value>,
    read: i64,
}

impl Screen {
    fn open() -> Self {
        let (client, commands) = mpsc::channel(128);
        let mut screen = Self {
            app: App {
                user: ME,
                client: Some(Client::from_parts(client, "/dev/null".into())),
                focused: true,
                ..App::default()
            },
            renderer: block_on(<Renderer as Headless>::new(
                Font::DEFAULT,
                Pixels(16.),
                None,
            ))
            .unwrap(),
            cache: Cache::new(),
            commands,
            history: (1..=120).map(message).collect(),
            requests: Vec::new(),
            read: 120,
        };
        screen.connect();
        let task = screen.app.open(ROOM, None);
        screen.run(task);
        screen
    }

    /// 停在第 60 条附近，气泡被视口上沿截断。
    fn open_in_the_middle() -> Self {
        let mut screen = Self::open();
        let task = screen.app.open(ROOM, Some(60));
        screen.run(task);
        screen.scroll(30.);
        assert!((50..=60).contains(&screen.top().0));
        screen.requests.clear();
        screen.read = 30;
        screen
    }

    fn event(&mut self, event: Event) {
        let task = self.app.event(event);
        self.run(task);
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.event(Event::Notification(method.into(), params));
    }

    fn reconnect(&mut self) {
        self.event(Event::Offline);
        self.connect();
    }

    fn connect(&mut self) {
        self.event(Event::Online(ME));
        self.event(crate::updates::listed(json!([
            {"id":ROOM,"kind":"group","username":"工作群","speech_role":0}])));
    }

    fn scroll(&mut self, y: f32) {
        self.run(
            operation::scroll_by("messages", operation::AbsoluteOffset { x: 0., y })
                .chain(self.app.timeline.measure(None, true)),
        );
    }

    fn top(&mut self) -> (i64, f32) {
        let task = self.app.timeline.measure(None, false);
        self.run(task);
        let top = self.app.timeline.top.unwrap();
        (top.id, top.offset)
    }

    fn last(&self) -> i64 {
        number(&self.app.timeline.messages.last().unwrap()["id"])
    }

    fn run(&mut self, task: Task<Action>) {
        if let Some(mut stream) = task::into_stream(task) {
            while let Some(action) = block_on(stream.next()) {
                match action {
                    iced_runtime::Action::Output(action) => {
                        let task = self.app.update(action);
                        self.run(task);
                    }
                    iced_runtime::Action::Widget(operation) => self.operate(operation),
                    _ => {}
                }
            }
        }
        while let Ok(command) = self.commands.try_recv() {
            if let Command::Call(method, params) = command {
                self.serve(method, params);
            }
        }
    }

    fn operate(&mut self, operation: Box<dyn Operation>) {
        let mut ui = UserInterface::build(
            self.app.view(),
            Size::new(1000., 700.),
            std::mem::take(&mut self.cache),
            &mut self.renderer,
        );
        let mut next = Some(operation);
        while let Some(mut operation) = next.take() {
            ui.operate(&self.renderer, operation.as_mut());
            if let Outcome::Chain(chained) = operation.finish() {
                next = Some(chained);
            }
        }
        self.cache = ui.into_cache();
    }

    fn serve(&mut self, method: &'static str, params: Value) {
        let result = match method {
            "mark_read" => {
                self.read = self.read.max(number(&params["message"]));
                json!({})
            }
            "get_messages" => {
                self.requests.push(params.clone());
                match self.page(&params) {
                    Some(page) => page,
                    None => {
                        return self.event(Event::CallFailed {
                            method,
                            reason: "会话不可用".into(),
                        });
                    }
                }
            }
            _ => return,
        };
        self.event(Event::Reply {
            method,
            params,
            result,
        });
    }

    fn page(&self, params: &Value) -> Option<Value> {
        let rows = &self.history;
        let (from, to) = if let Some(id) = params["around"].as_i64() {
            let i = rows
                .iter()
                .position(|m| m["id"] == id && m["deleted"] != true)?;
            (i.saturating_sub(20), (i + 21).min(rows.len()))
        } else if let Some(id) = params["after"].as_i64() {
            let i = rows.partition_point(|m| number(&m["id"]) <= id);
            (i, (i + 50).min(rows.len()))
        } else if let Some(id) = params["before"].as_i64() {
            let i = rows.partition_point(|m| number(&m["id"]) < id);
            (i.saturating_sub(50), i)
        } else {
            (rows.len().saturating_sub(50), rows.len())
        };
        Some(
            json!({"messages":rows[from..to],"has_more":from > 0,"has_newer":to < rows.len(),
            "read_positions":[{"user":ME,"message":self.read}]}),
        )
    }
}

fn message(id: i64) -> Value {
    json!({"id":id,"conversation":ROOM,"from":2,"content":"message","text":format!("第 {id} 条"),
        "timestamp":1_700_000_000,"reaction_revision":0,"reactions":[]})
}

fn reaction(id: i64, revision: i64) -> Value {
    json!({"conversation":ROOM,"message":id,"reaction_revision":revision,
        "reactions":[{"emoji":"👍","users":[2]}]})
}

fn retract(row: &mut Value) {
    row["deleted"] = true.into();
    row["text"] = "".into();
}

#[test]
fn reactions_change_one_message_and_keep_the_reader_in_place() {
    let mut screen = Screen::open_in_the_middle();
    let before = screen.top();
    let read = screen.read;
    screen.notify("reaction", reaction(75, 1));
    screen.event(Event::Reply {
        method: "set_message_reaction",
        params: json!({"conversation":ROOM,"message":76,"emoji":"👍"}),
        result: reaction(76, 1),
    });
    assert_eq!(screen.top(), before);
    assert_eq!(screen.read, read);
    assert!(screen.requests.is_empty());
    let reacted: Vec<_> = screen
        .app
        .timeline
        .messages
        .iter()
        .filter(|m| !items(&m["reactions"]).is_empty())
        .map(|m| number(&m["id"]))
        .collect();
    assert_eq!(reacted, [75, 76]);
}

#[test]
fn a_reaction_at_the_end_keeps_the_end_visible() {
    let mut screen = Screen::open();
    screen.notify("reaction", reaction(120, 1));
    screen.top();
    assert!(!screen.app.timeline.scrolled_up);
}

#[test]
fn a_reaction_received_while_loading_survives_the_older_snapshot() {
    let mut app = App::default();
    app.timeline.id = ROOM;
    app.page_changes.begin(ROOM);
    for revision in [2, 1] {
        let _ = app.event(Event::Notification(
            "reaction".into(),
            reaction(5, revision),
        ));
    }
    let _ = app.event(Event::Reply {
        method: "get_messages",
        params: json!({"conversation":ROOM}),
        result: json!({"messages":[message(5)]}),
    });
    assert_eq!(app.timeline.messages[0]["reaction_revision"], 2);
}

#[test]
fn preferences_keep_the_reader_in_place() {
    let mut screen = Screen::open_in_the_middle();
    let before = screen.top();
    let read = screen.read;
    for action in ["preferences", "notifications", "read"] {
        screen.notify(
            "conversation_view",
            json!({"conversation":ROOM,"action":action}),
        );
    }
    assert_eq!(screen.top(), before);
    assert_eq!(screen.read, read);
    assert!(screen.requests.is_empty());
}

#[test]
fn clearing_the_history_empties_and_reloads_the_chat() {
    let mut screen = Screen::open_in_the_middle();
    screen.history.clear();
    screen.notify(
        "conversation_view",
        json!({"conversation":ROOM,"action":"clear","through":120}),
    );
    assert!(screen.app.timeline.messages.is_empty());
    assert_eq!(screen.requests, [json!({"conversation":ROOM})]);
}

#[test]
fn overlays_delay_reading_until_escape() {
    let mut screen = Screen::open();
    let emoji = Action::Panel(kit::PanelEvent::Toggle(
        Panel::Emoji(screen.app.recent_emoji.first_tab()),
        Rectangle::default(),
    ));
    for action in [
        Action::ToggleSelection(120),
        emoji,
        Action::Sidebar(SidebarAction::Drawer(true)),
    ] {
        let task = screen.app.update(action);
        screen.run(task);
        let id = screen.last() + 1;
        screen.notify("message", message(id));
        assert_eq!(screen.read, id - 1);
        let task = screen.app.update(Action::Escape);
        screen.run(task);
        assert_eq!(screen.read, id);
    }
}

#[test]
fn reading_stops_at_the_last_visible_incoming_message() {
    let mut screen = Screen::open();
    screen.app.timeline.choose(120);
    screen.notify("message", message(121));
    let mut own = message(122);
    own["from"] = ME.into();
    screen.notify("message", own);
    let mut deleted = message(123);
    retract(&mut deleted);
    screen.notify("message", deleted);
    let task = screen.app.update(Action::Escape);
    screen.run(task);
    assert_eq!(screen.read, 121);
}

#[test]
fn reconnecting_returns_to_the_first_visible_message() {
    let mut screen = Screen::open_in_the_middle();
    let before = screen.top();
    screen.reconnect();
    let after = screen.top();
    assert_eq!(after.0, before.0);
    assert!((after.1 - before.1).abs() < 1.);
    assert!(screen.read < 80);
}

#[test]
fn reconnecting_at_the_end_shows_messages_sent_meanwhile() {
    let mut screen = Screen::open();
    screen.history.push(message(121));
    screen.reconnect();
    assert_eq!(screen.last(), 121);
    assert_eq!(screen.read, 121);
}

#[test]
fn messages_still_arrive_at_the_end_after_a_position_is_restored() {
    let mut screen = Screen::open();
    screen.scroll(-300.);
    let before = screen.top();
    screen.reconnect();
    assert_eq!(screen.top().0, before.0);
    assert!(screen.app.timeline.scrolled_up);
    for _ in 0..2 {
        screen.scroll(10_000.);
    }
    assert!(!screen.app.timeline.scrolled_up);
    screen.history.push(message(121));
    screen.notify("message", message(121));
    assert_eq!(screen.last(), 121);
    assert_eq!(screen.read, 121);
}

#[test]
fn a_message_received_with_an_older_page_still_shows_the_end() {
    let mut screen = Screen::open();
    let params = json!({"conversation":ROOM,"before":71});
    let result = screen.page(&params).unwrap();
    let older = screen.app.event(Event::Reply {
        method: "get_messages",
        params,
        result,
    });
    screen.notify("message", message(121));
    screen.run(older);
    screen.notify("message", message(122));
    assert!(!screen.app.timeline.scrolled_up);
    assert_eq!(screen.read, 122);
}

#[test]
fn a_message_growing_at_the_end_keeps_the_end_visible() {
    let mut screen = Screen::open();
    screen.scroll(-300.);
    assert!(screen.app.timeline.scrolled_up);
    screen.scroll(10_000.);
    let mut longer = message(120);
    longer["text"] = "长消息\n".repeat(12).into();
    screen.notify("message", longer);
    screen.scroll(0.);
    assert!(!screen.app.timeline.scrolled_up);
    screen.scroll(-20.);
    assert!(screen.app.timeline.scrolled_up);
}

#[test]
fn a_position_deleted_while_offline_falls_back_to_the_newest_page() {
    let mut screen = Screen::open_in_the_middle();
    let top = screen.top().0;
    screen.event(Event::Offline);
    retract(&mut screen.history[top as usize - 1]);
    screen.event(Event::Online(ME));
    assert_eq!(screen.last(), 120);
    screen.history.push(message(121));
    screen.notify("message", message(121));
    assert_eq!(screen.last(), 121);
}

#[test]
fn a_retracted_first_visible_message_still_restores_the_position() {
    let mut screen = Screen::open_in_the_middle();
    let top = screen.top().0;
    let row = &mut screen.history[top as usize - 1];
    retract(row);
    let update = row.clone();
    screen.notify("message_updated", update);
    let before = screen.top();
    screen.reconnect();
    assert_eq!(screen.top().0, before.0);
}

#[test]
fn a_request_failing_offline_keeps_the_position_for_the_reconnect() {
    let mut screen = Screen::open_in_the_middle();
    let before = screen.top();
    screen.event(Event::Offline);
    screen.event(Event::CallFailed {
        method: "get_messages",
        reason: "网络断开，恢复连接后再试".into(),
    });
    screen.event(Event::Online(ME));
    assert_eq!(screen.top().0, before.0);
}

#[test]
fn returning_to_a_room_shows_it_in_place_before_the_page_arrives() {
    let mut screen = Screen::open_in_the_middle();
    let before = screen.top();
    let task = screen.app.open(9, None);
    screen.run(task);
    screen.history.push(message(121));
    screen.read = 30;
    let task = screen.app.open(ROOM, None);
    let timeline = &screen.app.timeline;
    assert!(timeline.opening);
    assert!(timeline.messages.iter().any(|m| m["id"] == before.0));
    screen.run(task);
    let after = screen.top();
    assert_eq!(after.0, before.0);
    assert!((after.1 - before.1).abs() < 1.);
    assert!(!screen.app.timeline.opening);
    assert!(screen.read < 80);
}

#[test]
fn a_failed_page_keeps_the_shown_content_and_its_history() {
    let mut screen = Screen::open();
    let task = screen.app.open(9, None);
    screen.run(task);
    let _ = screen.app.open(ROOM, None);
    while screen.commands.try_recv().is_ok() {}
    screen.event(Event::CallFailed {
        method: "get_messages",
        reason: "服务器繁忙".into(),
    });
    assert_eq!(screen.last(), 120);
    assert!(screen.app.timeline.has_more && !screen.app.timeline.opening);
    screen.notify(
        "message_updated",
        json!({"conversation":9,"id":1,"deleted":true}),
    );
    assert!(
        screen.app.recent.take(9).is_none(),
        "不能再次显示已撤回的正文"
    );
}

#[test]
fn a_stored_page_shows_the_end_without_marking_it_read() {
    let mut screen = Screen::open();
    let task = screen.app.open(9, None);
    screen.run(task);
    screen.app.recent.take(ROOM);
    screen.read = 100;
    let params = json!({"conversation":ROOM});
    let mut result = screen.page(&params).unwrap();
    result["messages"].as_array_mut().unwrap().truncate(48);
    let _ = screen.app.open(ROOM, None);
    while screen.commands.try_recv().is_ok() {}
    screen.event(Event::StoredPage {
        conversation: ROOM,
        result,
    });
    assert_eq!((screen.last(), screen.read), (118, 100));
    assert!(screen.app.timeline.opening && !screen.app.timeline.scrolled_up);
    screen.serve("get_messages", params);
    assert_eq!((screen.last(), screen.read), (120, 120));
}
