//! 气泡中投票卡片和聊天记录卡片显示的内容，以及投票操作。
use super::*;

pub(crate) struct PollCard<'a> {
    pub kind: &'static str,
    /// 最近的投票人，最多三位。
    pub recent: &'a [Value],
    /// 可以点开的答案解析。
    pub solution: Option<&'a str>,
    pub options: Vec<Choice<'a>>,
    /// 已投票或已结束，选项显示百分比而不是单选框。
    pub results: bool,
    pub multiple: bool,
    pub pending: bool,
    pub footer: Footer,
}

pub(crate) struct Choice<'a> {
    pub position: i64,
    pub label: &'a str,
    pub votes: i64,
    pub percent: i64,
    pub mark: Mark,
}

/// 选项前的标记。结果中 Right 和 Wrong 用 online 与 danger 颜色，其余用 accent。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    None,
    /// 投票前已勾选，或结果中自己的选择。
    Chosen,
    Right,
    Wrong,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Footer {
    /// 链接「查看结果（N）」。
    Results(String),
    /// 多选的「投票」，是否可以提交。
    Submit(bool),
    /// 参与人数，是否居中。
    Count(String, bool),
}

pub(crate) struct BundleCard {
    pub lines: Vec<String>,
    pub count: String,
}

/// 消息菜单中可用的投票操作。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PollMenu {
    pub results: bool,
    pub retract: bool,
    pub finish: bool,
}

pub(crate) fn bundle_card(summary: &str) -> BundleCard {
    let lines: Vec<_> = summary.split('\n').collect();
    let last = lines.len() - 1;
    let mut shown: Vec<_> = lines[1.min(last)..last]
        .iter()
        .take(3)
        .map(|line| line.to_string())
        .collect();
    if lines.len() > 5 {
        shown[2].push('…');
    }
    BundleCard {
        lines: shown,
        count: if last > 0 { lines[last] } else { "" }.into(),
    }
}

fn bit(position: i64) -> i64 {
    if (1..=10).contains(&position) {
        1 << (position - 1)
    } else {
        0
    }
}

pub(crate) fn has_results(poll: &Value) -> bool {
    poll["anonymous"] == false
        && number(&poll["participants"]) > 0
        && (poll["closed"] == true || number(&poll["selection"]) != 0)
}

/// 取整后的百分比尽量凑足 100，票数相同的选项始终显示相同的数字。
pub(crate) fn percentages(poll: &Value) -> Vec<i64> {
    let total = number(&poll["participants"]);
    let votes: Vec<_> = items(&poll["options"])
        .iter()
        .map(|option| number(&option["votes"]))
        .collect();
    if total <= 0 {
        return vec![0; votes.len()];
    }
    let mut result: Vec<_> = votes.iter().map(|votes| 100 * votes / total).collect();
    let mut left = 100 - result.iter().sum::<i64>();
    if left <= 0 || left > result.len() as i64 {
        return result;
    }
    let rank = |i: usize| {
        (
            std::cmp::Reverse(100 * votes[i] % total),
            votes[i] * 100 / total,
        )
    };
    let mut order: Vec<_> = (0..result.len()).collect();
    order.sort_by_key(|&i| rank(i));
    for group in order.chunk_by(|&a, &b| rank(a) == rank(b)) {
        if left == 0 || rank(group[0]).0.0 == 0 {
            break;
        }
        if group.len() as i64 <= left {
            left -= group.len() as i64;
            for &i in group {
                result[i] += 1;
            }
        }
    }
    result
}

impl App {
    pub(crate) fn poll_card<'a>(&self, message: i64, poll: &'a Value) -> PollCard<'a> {
        let flag = |key: &str| poll[key] == true;
        let (closed, quiz, multiple) = (flag("closed"), flag("quiz"), flag("multiple"));
        let selection = number(&poll["selection"]);
        let results = closed || selection != 0;
        let marked = if results {
            selection
        } else {
            self.timeline.votes.get(&message).copied().unwrap_or(0)
        };
        let pending = self.records.voting.contains(&message);
        let percents = percentages(poll);
        let options = items(&poll["options"])
            .iter()
            .zip(percents)
            .map(|(option, percent)| {
                let position = number(&option["position"]);
                let chosen = marked & bit(position) != 0;
                Choice {
                    position,
                    label: string(&option["label"]),
                    votes: number(&option["votes"]),
                    percent,
                    mark: if results && number(&poll["correct"]) == position {
                        Mark::Right
                    } else if results && quiz && chosen {
                        Mark::Wrong
                    } else if chosen {
                        Mark::Chosen
                    } else {
                        Mark::None
                    },
                }
            })
            .collect();
        let participants = number(&poll["participants"]);
        let footer = if has_results(poll) {
            Footer::Results(format!("查看结果（{participants}）"))
        } else if multiple && !results {
            Footer::Submit(marked != 0 && !pending)
        } else {
            let count = match (participants, quiz) {
                (0, true) => "暂无作答".into(),
                (0, false) => "暂无投票".into(),
                (n, true) => format!("{n} 人作答"),
                (n, false) => format!("{n} 人投票"),
            };
            Footer::Count(count, !flag("anonymous") || multiple)
        };
        PollCard {
            kind: match (closed, quiz, flag("anonymous")) {
                (true, ..) => "最终结果",
                (_, true, true) => "匿名测验",
                (_, true, false) => "测验",
                (_, false, true) => "匿名投票",
                _ => "投票",
            },
            recent: items(&poll["recent"]),
            solution: Some(string(&poll["explanation"])).filter(|text| !text.is_empty()),
            options,
            results,
            multiple,
            pending,
            footer,
        }
    }

    pub(crate) fn poll_menu(&self, message: &Value) -> PollMenu {
        let poll = &message["poll"];
        let writable = self.connected
            && poll.is_object()
            && poll["closed"] != true
            && !self.records.voting.contains(&number(&message["id"]));
        PollMenu {
            results: has_results(poll),
            retract: writable && number(&poll["selection"]) != 0 && poll["quiz"] != true,
            finish: writable
                && (message["from"] == self.user
                    || number(&self.conversation()["speech_role"]) > 0),
        }
    }

    pub(super) fn choose(&mut self, message: i64, position: i64) -> Task<Action> {
        let poll = &find(&self.timeline.messages, message)["poll"];
        let known = items(&poll["options"])
            .iter()
            .any(|option| option["position"] == position);
        if !known || !self.can_vote(message) {
            return Task::none();
        }
        let multiple = poll["multiple"] == true;
        let marked = self.timeline.votes.entry(message).or_default();
        *marked = if multiple {
            *marked ^ bit(position)
        } else {
            bit(position)
        };
        let choices = *marked;
        if multiple {
            return Task::none();
        }
        self.cast(message, choices)
    }

    fn can_vote(&self, message: i64) -> bool {
        let poll = &find(&self.timeline.messages, message)["poll"];
        self.connected
            && poll.is_object()
            && poll["closed"] != true
            && number(&poll["selection"]) == 0
            && !self.records.voting.contains(&message)
    }

    pub(super) fn cast(&mut self, message: i64, choices: i64) -> Task<Action> {
        if choices == 0 || !self.can_vote(message) {
            return Task::none();
        }
        self.write_poll("vote_poll", message, json!({"choices":choices}))
    }

    pub(super) fn retract(&mut self, message: i64) -> Task<Action> {
        if !self
            .poll_menu(find(&self.timeline.messages, message))
            .retract
        {
            return Task::none();
        }
        self.write_poll("vote_poll", message, json!({"choices":0}))
    }

    pub(super) fn close_poll(&mut self, message: i64) -> Task<Action> {
        if !self
            .poll_menu(find(&self.timeline.messages, message))
            .finish
        {
            return Task::none();
        }
        self.write_poll("close_poll", message, json!({}))
    }

    fn write_poll(
        &mut self,
        method: &'static str,
        message: i64,
        mut params: Value,
    ) -> Task<Action> {
        let room = self.timeline.id;
        params["conversation"] = room.into();
        params["message"] = message.into();
        self.records.voting.insert(message);
        self.request(method, params, move |result| {
            Action::Record(RecordAction::Voted(room, message, result))
        })
    }

    pub(super) fn voted(
        &mut self,
        room: i64,
        message: i64,
        result: Result<Value, String>,
    ) -> Task<Action> {
        self.records.voting.remove(&message);
        if room != self.timeline.id {
            return Task::none();
        }
        if find(&self.timeline.messages, message)["poll"]["multiple"] != true {
            self.timeline.votes.remove(&message);
        }
        match result {
            Ok(reply) => self.update_poll(message, &reply["summary"]),
            Err(reason) => {
                self.fail(reason);
                Task::none()
            }
        }
    }

    pub(crate) fn update_poll(&mut self, message: i64, summary: &Value) -> Task<Action> {
        self.page_changes.record_poll(message, summary);
        let messages = &mut self.timeline.messages;
        if let Ok(i) = messages.binary_search_by_key(&message, |m| number(&m["id"])) {
            chat_client::merge::summary(&mut messages[i], summary);
        }
        self.render_results(message, summary)
    }

    /// 投票有了结果或消息已撤回后，本地的勾选不再有意义。
    pub(super) fn sync_ballots(&mut self) {
        let messages = &self.timeline.messages;
        self.timeline.votes.retain(|&id, _| {
            let message = find(messages, id);
            message["deleted"] != true
                && message["poll"]["closed"] != true
                && number(&message["poll"]["selection"]) == 0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_add_up_without_favouring_equal_options() {
        let percent = |participants, votes: &[i64]| {
            let options: Vec<_> = votes.iter().map(|votes| json!({"votes":votes})).collect();
            percentages(&json!({"participants":participants,"options":options}))
        };
        assert_eq!(percent(0, &[0, 0]), [0, 0]);
        assert_eq!(percent(3, &[1, 1, 1]), [33, 33, 33]);
        assert_eq!(percent(3, &[2, 1]), [67, 33]);
        assert_eq!(percent(6, &[3, 2, 1]), [50, 33, 17]);
        assert_eq!(percent(3, &[3, 2]), [100, 66]);
        assert_eq!(percent(7, &[5, 1, 1]), [72, 14, 14]);
    }

    #[test]
    fn a_card_describes_the_vote_and_its_footer() {
        let mut app = App::default();
        let mut poll = json!({"anonymous":false,"participants":0,"correct":0,"selection":0,
            "options":[{"position":1,"label":"甲","votes":0},{"position":2,"label":"乙","votes":0}]});
        let card = app.poll_card(5, &poll);
        assert_eq!(card.kind, "投票");
        assert_eq!(card.footer, Footer::Count("暂无投票".into(), true));
        poll["multiple"] = true.into();
        assert_eq!(app.poll_card(5, &poll).footer, Footer::Submit(false));
        app.timeline.votes.insert(5, 2);
        let card = app.poll_card(5, &poll);
        assert_eq!(card.footer, Footer::Submit(true));
        assert_eq!(card.options[1].mark, Mark::Chosen);
        poll = json!({"anonymous":true,"quiz":true,"participants":3,"correct":1,"selection":2,
            "options":poll["options"],"explanation":"因为"});
        let card = app.poll_card(5, &poll);
        assert_eq!(card.kind, "匿名测验");
        assert_eq!(card.footer, Footer::Count("3 人作答".into(), false));
        assert_eq!(
            [card.options[0].mark, card.options[1].mark],
            [Mark::Right, Mark::Wrong]
        );
        assert_eq!(card.solution, Some("因为"));
        poll["closed"] = true.into();
        poll["anonymous"] = false.into();
        let card = app.poll_card(5, &poll);
        assert_eq!(card.kind, "最终结果");
        assert_eq!(card.footer, Footer::Results("查看结果（3）".into()));
    }

    #[test]
    fn a_bundle_card_shows_three_lines_and_the_count() {
        let card = bundle_card("聊天记录\n甲：一\n乙：二\n丙：三\n丁：四\n共 6 条聊天记录");
        assert_eq!(card.lines, ["甲：一", "乙：二", "丙：三…"]);
        assert_eq!(card.count, "共 6 条聊天记录");
        let card = bundle_card("聊天记录\n甲：一\n共 1 条聊天记录");
        assert_eq!(card.lines, ["甲：一"]);
        assert!(bundle_card("").lines.is_empty());
    }

    #[test]
    fn multiple_choices_are_local_until_submitted_and_follow_the_voters_own_ballot() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.timeline.id = 3;
        let summary = |revision, selection| {
            json!({"revision":revision,"multiple":true,"selection":selection,
            "options":[{"position":1},{"position":2},{"position":3}]})
        };
        app.timeline.messages = vec![json!({"id":42,"content":"poll","poll":summary(1,0)})];
        for i in [1, 2, 3, 2, 4] {
            let _ = app.update(Action::Record(RecordAction::Choose(42, i)));
        }
        assert_eq!(app.timeline.votes[&42], 5);
        assert_eq!(app.timeline.messages[0]["poll"]["selection"], 0);
        for (revision, selection) in [(2, 0), (3, 2), (4, 0)] {
            let _ = app.update(Action::Events(vec![Event::Notification(
                "poll_updated".into(),
                json!({
                    "conversation":3,"message":42,"summary":summary(revision,selection)
                }),
            )]));
            assert_eq!(
                app.timeline.votes.get(&42).copied(),
                (revision == 2).then_some(5)
            );
        }
    }

    #[test]
    fn a_vote_is_sent_once_and_a_failure_clears_the_single_choice() {
        let mut app = App {
            connected: true,
            ..App::default()
        };
        app.timeline.id = 3;
        app.timeline.messages = vec![json!({"id":42,"from":9,"content":"poll",
            "poll":{"revision":1,"options":[{"position":1},{"position":2}]}})];
        let _ = app.choose(42, 2);
        assert!(app.records.voting.contains(&42));
        let _ = app.choose(42, 1);
        assert_eq!(app.timeline.votes[&42], 2);
        let _ = app.voted(3, 42, Err("投票失败".into()));
        assert!(app.records.voting.is_empty() && app.timeline.votes.is_empty());
        let menu = app.poll_menu(&app.timeline.messages[0]);
        assert_eq!(menu, PollMenu::default());
        let reply = json!({"summary":{"revision":2,"selection":2,"participants":1,
            "anonymous":false,"options":[]}});
        let _ = app.voted(3, 42, Ok(reply));
        let menu = app.poll_menu(&app.timeline.messages[0]);
        assert_eq!(
            (menu.results, menu.retract, menu.finish),
            (true, true, false)
        );
    }
}
