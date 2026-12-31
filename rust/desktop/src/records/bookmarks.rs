//! 消息收藏。
use super::{GAP, MARGIN, RecordAction};
use crate::{
    appearance::rgb,
    kit::{Entry, Kit, Look, Place, Popup, Size, Spot, icon, press},
    panels::people::Rows,
    sidebar::excerpt,
    view::Ui,
    *,
};
use chrono::{DateTime, Local};
use iced::{
    Center, Fill, Padding,
    widget::{column, container, row, space},
};
use std::time::Duration;

const LIST: &str = "bookmarks";
const SEARCH: &str = "bookmark-search";
const WIDTH: f32 = 720.;
const HEIGHT: f32 = 480.;
const DELAY: Duration = Duration::from_millis(150);
const LOADING: &str = "正在加载…";
const AVATAR: u16 = 40;
const EDGE: f32 = 11.;
const HEAD: f32 = 19.;

#[derive(Default)]
pub(crate) struct Bookmarks {
    query: String,
    rows: Vec<Value>,
    next: Option<i64>,
    /// 每次重新查询时递增，用来丢弃迟到的结果。
    turn: u64,
    loading: bool,
    error: String,
    removing: Option<i64>,
    feedback: String,
}

#[derive(Clone, Debug)]
pub(crate) enum BookmarkAction {
    Query(String),
    Submit,
    /// 停止输入一小段时间后才查询。
    Due(u64),
    Loaded(u64, Result<Value, String>),
    More,
    Scrolled(Place),
    Menu(i64, Spot),
    Remove(i64),
    Removed(i64, Result<(), String>),
}

impl From<BookmarkAction> for Action {
    fn from(action: BookmarkAction) -> Self {
        Self::Record(RecordAction::Bookmarks(action))
    }
}

impl Bookmarks {
    fn restart(&mut self) -> u64 {
        self.turn += 1;
        self.rows.clear();
        self.next = None;
        self.error.clear();
        self.loading = true;
        self.turn
    }

    fn receive(&mut self, turn: u64, result: Result<Value, String>) {
        if turn != self.turn {
            return;
        }
        self.loading = false;
        match result {
            Ok(page) => {
                self.rows.extend_from_slice(items(&page["bookmarks"]));
                self.next = page["next_before"].as_i64();
            }
            Err(reason) => self.error = reason,
        }
    }

    /// 这个事件是否可能改变列表。
    fn affected(&self, method: &str, params: &Value) -> bool {
        match method {
            "message_bookmark_changed" | "conversation" | "conversation_view" => true,
            "message_updated" => {
                self.loading
                    || !self.query.is_empty()
                    || self.rows.iter().any(|row| row["message"] == params["id"])
            }
            _ => false,
        }
    }
}

fn row_id(bookmark: &Value) -> String {
    format!("bookmark:{}", bookmark["message"])
}

fn summary(bookmark: &Value) -> &str {
    if bookmark["source"].is_null() {
        return "原消息已不可访问";
    }
    match string(&bookmark["attachment_type"]) {
        "" => string(&bookmark["source"]["snippet"]),
        kind if kind.starts_with("image/") => "[图片]",
        kind if kind.starts_with("audio/") => "[语音]",
        _ => "[文件]",
    }
}

fn saved_at(bookmark: &Value) -> String {
    DateTime::from_timestamp_millis(number(&bookmark["created_at"])).map_or_else(
        String::new,
        |time| {
            let time = time.with_timezone(&Local);
            format!("收藏于 {}", time.format("%Y-%m-%d %H:%M:%S"))
        },
    )
}

impl App {
    pub(super) fn open_bookmarks(&mut self) -> Task<Action> {
        self.records.bookmarks = Bookmarks {
            turn: self.records.bookmarks.turn,
            ..Bookmarks::default()
        };
        self.people.current = None;
        self.push_dialog(Dialog::Bookmarks);
        let turn = self.records.bookmarks.restart();
        Task::batch([operation::focus(SEARCH), self.fetch_bookmarks(turn)])
    }

    fn fetch_bookmarks(&mut self, turn: u64) -> Task<Action> {
        let state = &mut self.records.bookmarks;
        state.loading = true;
        state.error.clear();
        let mut params = json!({});
        let query = state.query.trim();
        if !query.is_empty() {
            params["query"] = query.into();
        }
        if let Some(before) = state.next {
            params["before"] = before.into();
        }
        self.request("list_message_bookmarks", params, move |result| {
            BookmarkAction::Loaded(turn, result).into()
        })
    }

    fn refresh_bookmarks(&mut self) -> Task<Action> {
        let turn = self.records.bookmarks.restart();
        Task::perform(tokio::time::sleep(DELAY), move |()| {
            BookmarkAction::Due(turn).into()
        })
    }

    pub(super) fn bookmarks_changed(&mut self, method: &str, params: &Value) -> Task<Action> {
        if self.dialogs.contains(&Dialog::Bookmarks)
            && self.records.bookmarks.affected(method, params)
        {
            return self.refresh_bookmarks();
        }
        Task::none()
    }

    pub(super) fn bookmarks_update(&mut self, action: BookmarkAction) -> Task<Action> {
        let state = &mut self.records.bookmarks;
        match action {
            BookmarkAction::Query(query) => {
                state.query = query;
                self.people.current = None;
                return self.refresh_bookmarks();
            }
            BookmarkAction::Submit => {
                let turn = state.restart();
                return self.fetch_bookmarks(turn);
            }
            BookmarkAction::Due(turn) if turn == state.turn => return self.fetch_bookmarks(turn),
            BookmarkAction::Due(_) => {}
            BookmarkAction::Loaded(turn, result) => {
                state.receive(turn, result);
                let sources: Vec<Value> = state
                    .rows
                    .iter()
                    .map(|row| json!({"id":row["source"]["from"]}))
                    .collect();
                return self.load_avatars(&sources);
            }
            BookmarkAction::Scrolled(place) if place.above <= 0. || place.below > 0. => {}
            BookmarkAction::More | BookmarkAction::Scrolled(_) => {
                if state.next.is_some() && !state.loading {
                    let turn = state.turn;
                    return self.fetch_bookmarks(turn);
                }
            }
            BookmarkAction::Menu(message, spot) => {
                let Some(bookmark) = state.rows.iter().find(|row| row["message"] == message) else {
                    return Task::none();
                };
                self.people.current = Some(row_id(bookmark));
                let mut entries = Vec::new();
                if let Some(open) = locate(bookmark) {
                    entries.push(Entry::plain("定位原消息", open));
                }
                let remove = Entry::plain("取消收藏", BookmarkAction::Remove(message).into());
                entries.push(remove.enabled(state.removing.is_none()));
                return Task::done(Popup::at_cursor(spot, entries));
            }
            BookmarkAction::Remove(message) => {
                state.removing = Some(message);
                state.feedback.clear();
                return self.request(
                    "set_message_bookmark",
                    json!({"message":message,"bookmarked":false}),
                    move |result| BookmarkAction::Removed(message, result.map(drop)).into(),
                );
            }
            BookmarkAction::Removed(message, result) if state.removing == Some(message) => {
                state.removing = None;
                match result {
                    Ok(()) => {
                        state.feedback = "已取消收藏".into();
                        return self.refresh_bookmarks();
                    }
                    Err(reason) => state.feedback = reason,
                }
            }
            BookmarkAction::Removed(..) => {}
        }
        Task::none()
    }

    pub(crate) fn bookmark_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.records.bookmarks.rows.iter().map(row_id).collect(),
        }
    }

    pub(super) fn bookmarks_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.records.bookmarks;
        let search = kit.search("搜索收藏", &state.query, |field| {
            field
                .id(SEARCH)
                .on_input(|query| BookmarkAction::Query(query).into())
                .on_submit(BookmarkAction::Submit.into())
        });
        let list: Ui<'_> = if !state.rows.is_empty() {
            let rows = state
                .rows
                .iter()
                .enumerate()
                .map(|(index, bookmark)| self.bookmark_row(bookmark, index == 0));
            kit.scroll(column(rows))
                .id(LIST)
                .on_scroll(|place| BookmarkAction::Scrolled(place).into())
                .width(Fill)
                .height(Fill)
                .into()
        } else if state.loading {
            container(kit.loading(LOADING)).center(Fill).into()
        } else if !state.error.is_empty() {
            space::vertical().height(Fill).into()
        } else {
            let message = if state.query.trim().is_empty() {
                "暂无收藏"
            } else {
                "没有匹配的收藏消息"
            };
            kit.empty_state(Some(icon!("bookmark")), message, "", Vec::new())
        };
        let status = if state.loading && !state.rows.is_empty() {
            LOADING
        } else {
            state.error.as_str()
        };
        let line =
            |text: &'_ str| (!text.is_empty()).then(|| kit.text(text.to_owned(), Size::Body));
        let more = state.next.is_some().then(|| {
            let more = kit
                .button("加载更多", Look::Plain)
                .on_press_maybe((!state.loading).then_some(BookmarkAction::More.into()));
            container(more).center_x(Fill)
        });
        let body = column![search, container(list).height(Fill)]
            .push(line(status))
            .push(line(&state.feedback))
            .push(more);
        kit.dialog_box(
            column![
                kit.dialog_title("消息收藏", None),
                body.spacing(GAP).padding(MARGIN).height(Fill)
            ],
            WIDTH,
            HEIGHT,
        )
    }

    fn bookmark_row<'a>(&'a self, bookmark: &'a Value, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let source = &bookmark["source"];
        let message = number(&bookmark["message"]);
        let room = WIDTH - 2. - 2. * MARGIN - 10. - f32::from(AVATAR) - 10. - EDGE;
        let avatar = (!source.is_null()).then(|| {
            let from = number(&source["from"]);
            self.avatar_sized(string(&source["username"]), from, false, AVATAR)
        });
        let query = excerpt::simplified(&self.records.bookmarks.query);
        let content = column![
            headline(kit, source, room),
            space::vertical().height(2),
            container(kit.excerpt_lines(summary(bookmark), &query, room)).height(38),
            container(kit.secondary(saved_at(bookmark), Size::Small)).center_y(17),
        ];
        let line = row![
            container(space::horizontal()).width(10).height(Fill),
            container(avatar)
                .width(f32::from(AVATAR))
                .padding(Padding::ZERO.top(9)),
            container(content)
                .width(Fill)
                .padding(Padding::ZERO.top(7).left(10).right(EDGE)),
        ];
        let row = press(line)
            .width(Fill)
            .height(87)
            .on_press_maybe(locate(bookmark))
            .on_context(move |spot| BookmarkAction::Menu(message, spot).into());
        self.list_row(row, row_id(bookmark), first).into()
    }
}

/// 第一行：发送者、所在会话和时间。
fn headline(kit: Kit, source: &Value, room: f32) -> Ui<'static> {
    if source.is_null() {
        return space::vertical().height(HEAD).into();
    }
    let time = excerpt::time(number(&source["timestamp"]));
    let (sender, title) = (string(&source["username"]), string(&source["title"]));
    let place = if title.is_empty() || title == sender {
        String::new()
    } else {
        format!(" · {title}")
    };
    let free = room - kit.width(&time, Size::Small, kit.regular_font()) - 10.;
    let bold = kit.semibold_font();
    let limit = if place.is_empty() { free } else { free / 2. };
    let sender = kit.elide(sender, Size::Body, bold, limit);
    let rest = free - kit.width(&sender, Size::Body, bold);
    let place = kit.elide(&place, Size::Small, kit.regular_font(), rest);
    row![
        kit.semibold(sender, Size::Body)
            .color(rgb(kit.colors().text)),
        kit.secondary(place, Size::Small),
        space::horizontal(),
        kit.muted(time, Size::Small)
    ]
    .align_y(Center)
    .height(HEAD)
    .into()
}

fn locate(bookmark: &Value) -> Option<Action> {
    let source = &bookmark["source"];
    (!source.is_null()).then(|| {
        Action::Open(
            number(&source["conversation"]),
            Some(number(&bookmark["message"])),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(ids: &[i64], next: Option<i64>) -> Value {
        let rows: Vec<Value> = ids.iter().map(|id| json!({"message":id})).collect();
        json!({"bookmarks":rows,"next_before":next})
    }

    #[test]
    fn pages_are_appended_and_late_answers_dropped() {
        let mut state = Bookmarks::default();
        let old = state.restart();
        let turn = state.restart();
        state.receive(old, Ok(page(&[9], None)));
        assert!(state.rows.is_empty() && state.loading);
        state.receive(turn, Ok(page(&[8, 7], Some(7))));
        state.receive(turn, Ok(page(&[6], None)));
        assert_eq!(state.rows.len(), 3);
        assert_eq!(state.next, None);
        assert!(!state.loading);
    }

    #[test]
    fn only_events_that_can_change_the_list_refresh_it() {
        let mut state = Bookmarks::default();
        let turn = state.restart();
        state.receive(turn, Ok(page(&[8], None)));
        assert!(state.affected("message_bookmark_changed", &json!({"message":3})));
        assert!(state.affected("message_updated", &json!({"id":8})));
        assert!(!state.affected("message_updated", &json!({"id":3})));
        assert!(!state.affected("typing", &json!({})));
        state.query = "计划".into();
        assert!(state.affected("message_updated", &json!({"id":3})));
    }

    #[test]
    fn attachments_are_named_by_kind() {
        let bookmark = |kind| json!({"source":{"snippet":"正文"},"attachment_type":kind});
        assert_eq!(summary(&bookmark("")), "正文");
        assert_eq!(summary(&bookmark("image/png")), "[图片]");
        assert_eq!(summary(&bookmark("audio/ogg")), "[语音]");
        assert_eq!(summary(&bookmark("text/plain")), "[文件]");
        assert_eq!(summary(&json!({"source":null})), "原消息已不可访问");
        assert!(locate(&json!({"source":null,"message":4})).is_none());
    }
}
