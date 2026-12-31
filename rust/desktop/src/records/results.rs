//! 投票结果：宽窗口显示在聊天右侧，窄窗口替代消息列表。
use super::{
    RecordAction,
    card::{has_results, percentages},
    locate,
};
use crate::{
    appearance::rgb,
    kit::{Face, Look, Size, icon, press},
    view::{Ui, margins},
    *,
};
use iced::{
    Center, Fill, Padding, border,
    widget::{column, container, opaque, row, space, stack},
};
use std::collections::BTreeMap;

const FIRST_PAGE: i64 = 15;
const COLLAPSED: i64 = 10;
const STEP: i64 = 50;
const SIDE_BY_SIDE: f32 = 1100.;
const AREA: &str = "poll-results";
/// Qt 的按钮把头像和名字隔开的距离。
const VOTER_GAP: f32 = 4.;

pub(crate) struct Results {
    room: i64,
    pub message: i64,
    question: String,
    summary: Value,
    error: Option<String>,
    groups: BTreeMap<i64, Group>,
    /// 每次请求递增，用来丢弃过期的答复。
    serial: u64,
}

#[derive(Default)]
struct Group {
    votes: i64,
    members: Vec<Value>,
    after: i64,
    wanted: i64,
    request: Option<u64>,
    failed: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum ResultsAction {
    Refreshed(i64, Result<Value, String>),
    More(i64),
    Collapse(i64),
    Voters {
        serial: u64,
        choice: i64,
        result: Result<Value, String>,
    },
    Close,
}

impl Group {
    fn limit(&self) -> i64 {
        match self.wanted {
            0 if self.votes <= FIRST_PAGE => FIRST_PAGE,
            0 => COLLAPSED,
            wanted => wanted,
        }
    }

    fn shown(&self) -> usize {
        (self.limit() as usize).min(self.members.len())
    }

    fn expanded(&self) -> bool {
        self.wanted > 0 && self.votes > FIRST_PAGE
    }
}

impl Results {
    fn new(room: i64, message: i64, question: &str) -> Self {
        Self {
            room,
            message,
            question: question.into(),
            summary: Value::Null,
            error: None,
            groups: BTreeMap::new(),
            serial: 0,
        }
    }

    /// 更新票数，返回需要重新读取投票人的选项。单次投票没有改变票数的选项保留已读取的内容。
    fn render(&mut self, summary: &Value) -> Vec<i64> {
        let previous = number(&self.summary["revision"]);
        let revision = number(&summary["revision"]);
        if revision <= previous {
            return Vec::new();
        }
        self.summary = summary.clone();
        self.error = None;
        let mut stale = Vec::new();
        for option in items(&summary["options"]) {
            let (choice, votes) = (number(&option["position"]), number(&option["votes"]));
            if votes == 0 {
                self.groups.remove(&choice);
                continue;
            }
            let group = self.groups.entry(choice).or_default();
            if previous + 1 == revision && group.votes == votes {
                continue;
            }
            group.votes = votes;
            group.after = 0;
            group.request = None;
            stale.push(choice);
        }
        stale
    }

    /// 返回还没有读够时下一页的起点。
    fn receive(&mut self, choice: i64, serial: u64, result: Result<Value, String>) -> bool {
        let Some(group) = self.groups.get_mut(&choice) else {
            return false;
        };
        if group.request != Some(serial) {
            return false;
        }
        group.request = None;
        match result {
            Ok(page) => {
                if group.after == 0 {
                    group.members.clear();
                }
                group.members.extend_from_slice(items(&page["members"]));
                group.after = number(&page["next"]);
                group.after != 0 && (group.members.len() as i64) < group.limit()
            }
            Err(_) => {
                group.failed = true;
                false
            }
        }
    }

    /// 展开更多，返回是否需要读取下一页。
    fn expand(&mut self, choice: i64) -> bool {
        let Some(group) = self.groups.get_mut(&choice) else {
            return false;
        };
        if group.request.is_some() {
            return false;
        }
        if group.members.len() as i64 >= group.limit() {
            group.wanted = group.votes.min(group.limit() + STEP);
        }
        (group.members.len() as i64) < group.limit()
    }
}

impl App {
    pub(super) fn open_results(&mut self, message: i64) -> Task<Action> {
        let room = self.timeline.id;
        let row = find(&self.timeline.messages, message);
        if row["deleted"] == true || !has_results(&row["poll"]) {
            return Task::none();
        }
        let summary = row["poll"].clone();
        self.records.results = Some(Results::new(room, message, string(&row["text"])));
        let loading = self.render_results(message, &summary);
        let params = json!({"conversation":room,"message":message});
        let refresh = self.request("get_poll", params, move |result| {
            Action::Record(RecordAction::Results(ResultsAction::Refreshed(
                message, result,
            )))
        });
        Task::batch([loading, refresh])
    }

    pub(super) fn render_results(&mut self, message: i64, summary: &Value) -> Task<Action> {
        let Some(results) = &mut self.records.results else {
            return Task::none();
        };
        if results.message != message {
            return Task::none();
        }
        let stale = results.render(summary);
        if !has_results(&results.summary) {
            self.records.results = None;
            return Task::none();
        }
        Task::batch(stale.into_iter().map(|choice| self.load_voters(choice)))
    }

    fn load_voters(&mut self, choice: i64) -> Task<Action> {
        let Some(results) = &mut self.records.results else {
            return Task::none();
        };
        let Some(group) = results.groups.get_mut(&choice) else {
            return Task::none();
        };
        results.serial += 1;
        let serial = results.serial;
        group.request = Some(serial);
        group.failed = false;
        let mut params =
            json!({"conversation":results.room,"message":results.message,"choice":choice});
        if group.after != 0 {
            params["after"] = group.after.into();
        }
        self.request("get_poll_voters", params, move |result| {
            Action::Record(RecordAction::Results(ResultsAction::Voters {
                serial,
                choice,
                result,
            }))
        })
    }

    pub(super) fn results_update(&mut self, action: ResultsAction) -> Task<Action> {
        let Some(results) = &mut self.records.results else {
            return Task::none();
        };
        match action {
            ResultsAction::Refreshed(message, Ok(reply)) => {
                return self.update_poll(message, &reply["summary"]);
            }
            ResultsAction::Refreshed(message, Err(reason)) => {
                if results.message == message {
                    results.error = Some(reason);
                }
            }
            ResultsAction::More(choice) => {
                if results.expand(choice) {
                    return self.load_voters(choice);
                }
            }
            ResultsAction::Collapse(choice) => {
                if let Some(group) = results.groups.get_mut(&choice) {
                    group.wanted = 0;
                    return locate::align(AREA, group_id(choice));
                }
            }
            ResultsAction::Voters {
                serial,
                choice,
                result,
            } => {
                let people = result.as_ref().ok().map(|page| page["members"].clone());
                let more = results.receive(choice, serial, result);
                let avatars = self.load_avatars(people.as_ref().map_or(&[], |rows| items(rows)));
                if more {
                    return Task::batch([avatars, self.load_voters(choice)]);
                }
                return avatars;
            }
            ResultsAction::Close => {
                self.records.results = None;
                return operation::focus("compose");
            }
        }
        Task::none()
    }

    /// 改名或换头像后，重新读取包含此人的选项。
    pub(crate) fn refresh_voter(&mut self, user: i64) -> Task<Action> {
        let Some(results) = &mut self.records.results else {
            return Task::none();
        };
        let mut stale = Vec::new();
        for (&choice, group) in &mut results.groups {
            if group.members.iter().any(|person| person["id"] == user) {
                group.after = 0;
                stale.push(choice);
            }
        }
        Task::batch(stale.into_iter().map(|choice| self.load_voters(choice)))
    }

    /// 离开会话、断线或消息撤回后结果不再可看。
    pub(super) fn sync_results(&mut self) {
        if let Some(results) = &self.records.results
            && (!self.connected
                || results.room != self.timeline.id
                || find(&self.timeline.messages, results.message)["deleted"] == true)
        {
            self.records.results = None;
        }
    }

    /// 聊天区，以及打开着的投票结果。
    pub(crate) fn with_results<'a>(&'a self, chat: Ui<'a>) -> Ui<'a> {
        let results = &self.records.results;
        let wide = self.window.width >= SIDE_BY_SIDE;
        let panel = results.as_ref().map(|results| self.results_view(results));
        let (side, cover) = if wide { (panel, None) } else { (None, panel) };
        let width = f32::from(self.kit().metrics().poll.results_side_min_width);
        // 聊天区始终留在同一层，打开和关闭结果时不丢失滚动位置。
        let page = row![container(chat).width(Fill).height(Fill)]
            .push(side.map(|panel| container(panel).width(width)));
        stack![page].push(cover.map(opaque)).into()
    }

    fn results_view<'a>(&'a self, results: &'a Results) -> Ui<'a> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().poll;
        let quiz = results.summary["quiz"] == true;
        let act = |action| Action::Record(RecordAction::Results(action));
        let edge = move |vertical: bool| {
            let line =
                container(space::horizontal()).style(move |_| container::background(rgb(c.border)));
            if vertical {
                line.width(1).height(Fill)
            } else {
                line.width(Fill).height(1)
            }
        };
        let icon = kit.glyph(icon!("back"), sizes.results_nav_icon, rgb(c.text_secondary));
        let back = press(container(icon).center(f32::from(sizes.results_nav_button)))
            .on_press(act(ResultsAction::Close))
            .look(kit, Look::Compose);
        let back = kit.tooltip(back, "返回 (Esc)");
        let title = if quiz { "测验结果" } else { "投票结果" };
        let bar = container(
            row![back, kit.semibold(title, Size::Title).width(Fill)]
                .spacing(f32::from(sizes.results_bar_spacing))
                .align_y(Center),
        )
        .padding(margins(sizes.results_bar_margins))
        .style(move |_| container::background(rgb(c.chat_title_bar)));

        let voted = number(&results.summary["participants"]);
        let mut status = format!("{voted} 人{}", if quiz { "作答" } else { "投票" });
        if results.summary["closed"] == true {
            status = format!("最终结果 · {status}");
        }
        let status = results.error.clone().unwrap_or(status);
        let mut body = column![
            container(kit.semibold(results.question.as_str(), Size::Large))
                .padding(margins(sizes.results_heading_margins)),
            container(kit.secondary(status, Size::Meta))
                .padding(margins(sizes.results_status_margins)),
        ]
        .width(Fill)
        .padding(margins(sizes.results_column_margins));
        let percents = percentages(&results.summary);
        for (option, percent) in items(&results.summary["options"]).iter().zip(percents) {
            let choice = number(&option["position"]);
            let Some(group) = results.groups.get(&choice) else {
                continue;
            };
            let label = format!("{} — {percent}%", string(&option["label"]));
            let tally: Ui<'_> = if group.expanded() {
                press(kit.tinted("收起", Size::Body, c.accent))
                    .on_press(act(ResultsAction::Collapse(choice)))
                    .padding([0, 8])
                    .paint(move |status, focused| self.results_face(status, focused))
                    .into()
            } else {
                kit.secondary(format!("{} 票", group.votes), Size::Meta)
                    .into()
            };
            let heading = container(
                row![kit.secondary(label, Size::Meta).width(Fill), tally]
                    .spacing(6)
                    .align_y(Center),
            )
            .padding(margins(sizes.results_option_line_margins))
            .style(move |_| container::background(rgb(c.canvas)));
            let mut rows = column![].padding(margins(sizes.results_rows_margins));
            for person in &group.members[..group.shown()] {
                rows = rows.push(self.voter(person));
            }
            let mut section = column![edge(false), heading, edge(false), rows];
            if group.votes > group.shown() as i64 {
                let label = if group.failed {
                    "加载失败，点击重试".into()
                } else if group.request.is_some() {
                    "正在加载…".into()
                } else {
                    format!("显示更多（{}）", group.votes - group.shown() as i64)
                };
                section = section.push(
                    press(kit.semibold(label, Size::Body).color(rgb(c.accent)))
                        .on_press_maybe(
                            group
                                .request
                                .is_none()
                                .then(|| act(ResultsAction::More(choice))),
                        )
                        .width(Fill)
                        .padding(Padding::from([11, 23]).left(72))
                        .paint(move |status, focused| self.results_face(status, focused)),
                );
            }
            body = body.push(
                container(section.padding(margins(sizes.results_option_margins)))
                    .id(group_id(choice)),
            );
        }
        let page = column![bar, edge(false), kit.scroll(body).id(AREA).height(Fill)];
        row![
            edge(true),
            container(page)
                .width(Fill)
                .height(Fill)
                .style(move |_| container::background(rgb(c.surface)))
        ]
        .into()
    }

    fn results_face(&self, status: kit::Status, focused: bool) -> Face {
        let c = self.kit().colors();
        let hovered = matches!(status, kit::Status::Hovered | kit::Status::Pressed);
        Face {
            background: hovered.then(|| rgb(c.canvas_hover).into()),
            text: None,
            border: border::width(1).color(if focused {
                rgb(c.focus)
            } else {
                iced::Color::TRANSPARENT
            }),
            ..Face::default()
        }
    }

    fn voter<'a>(&'a self, person: &'a Value) -> Ui<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().poll;
        let label = name(person);
        press(
            row![
                self.avatar_sized(label, number(&person["id"]), false, sizes.voter_avatar),
                kit.text(label, Size::Body)
                    .wrapping(iced::widget::text::Wrapping::None)
            ]
            .spacing(VOTER_GAP)
            .align_y(Center),
        )
        .on_press(Action::Show(Dialog::User(number(&person["id"]))))
        .width(Fill)
        .padding(Padding::from([7, 23]).left(15))
        .paint(move |status, focused| self.results_face(status, focused))
        .into()
    }
}

fn group_id(choice: i64) -> iced::widget::Id {
    format!("poll-group-{choice}").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(revision: i64, votes: [i64; 2]) -> Value {
        json!({"revision":revision,"selection":1,"anonymous":false,"participants":20,
            "options":[{"position":1,"votes":votes[0]},{"position":2,"votes":votes[1]}]})
    }

    fn page(ids: std::ops::Range<i64>, next: i64) -> Result<Value, String> {
        let members: Vec<_> = ids.map(|id| json!({"id":id})).collect();
        Ok(json!({"members":members,"next":next}))
    }

    #[test]
    fn unaffected_options_keep_their_voters_and_old_replies_are_dropped() {
        let mut results = Results::new(7, 10, "");
        assert_eq!(results.render(&summary(1, [2, 0])), [1]);
        results.groups.get_mut(&1).unwrap().request = Some(1);
        assert!(!results.receive(1, 1, page(1..3, 0)));
        assert_eq!(results.render(&summary(2, [2, 1])), [2]);
        assert_eq!(results.groups[&1].members.len(), 2);
        assert_eq!(
            results.render(&summary(4, [2, 1])),
            [1, 2],
            "中间漏了一次更新"
        );
        assert!(results.render(&summary(3, [9, 9])).is_empty());
        results.groups.get_mut(&1).unwrap().request = Some(3);
        assert!(!results.receive(1, 2, page(5..9, 0)));
        assert_eq!(results.groups[&1].members.len(), 2);
        assert!(!results.receive(1, 3, page(3..4, 0)));
        assert_eq!(results.groups[&1].members, [json!({"id":3})]);
    }

    #[test]
    fn long_groups_open_in_steps_and_collapse() {
        let mut results = Results::new(7, 10, "");
        results.render(&summary(1, [100, 0]));
        let group = results.groups.get_mut(&1).unwrap();
        group.request = Some(1);
        assert_eq!(group.limit(), 10);
        assert!(!results.receive(1, 1, page(0..50, 50)));
        assert_eq!(results.groups[&1].shown(), 10);
        assert!(results.expand(1), "60 位中已有 50 位");
        assert!(results.groups[&1].expanded());
        results.groups.get_mut(&1).unwrap().request = Some(2);
        assert!(!results.expand(1));
        results.receive(1, 2, Err("超时".into()));
        assert!(results.groups[&1].failed && results.expand(1));
    }

    #[test]
    fn results_close_when_they_are_no_longer_visible() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.timeline.id = 7;
        app.timeline.messages = vec![json!({"id":10,"content":"poll","poll":summary(1, [1, 0])})];
        let _ = app.open_results(10);
        assert!(app.records.results.is_some());
        let _ = app.update_poll(10, &json!({"revision":2,"selection":0,"anonymous":false}));
        assert!(app.records.results.is_none());
        app.timeline.messages[0]["poll"] = summary(3, [1, 0]);
        let _ = app.open_results(10);
        app.timeline.messages[0]["deleted"] = true.into();
        app.sync_results();
        assert!(app.records.results.is_none());
    }
}
