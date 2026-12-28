use super::*;
use crate::view::*;
use iced::{
    Center, Fill,
    widget::{column, mouse_area, row, space, text},
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Mode {
    #[default]
    Single,
    Multiple,
    Quiz,
}

#[derive(Default)]
pub(super) struct PollForm {
    pub question: String,
    pub options: Vec<String>,
    pub explanation: String,
    pub mode: Mode,
    pub named: bool,
    pub correct: Option<usize>,
    pub dragging: Option<usize>,
}

impl PollForm {
    pub fn edit(&mut self, index: usize, value: String) {
        if index == self.options.len() && index < 10 {
            self.options.push(value);
        } else if let Some(old) = self.options.get_mut(index) {
            *old = value;
        }
        if self.correct == Some(index)
            && self.options.get(index).is_none_or(|s| s.trim().is_empty())
        {
            self.correct = None;
        }
        while self.options.last().is_some_and(String::is_empty) {
            self.options.pop();
        }
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.options.len() {
            return;
        }
        self.options.remove(index);
        self.correct = self
            .correct
            .filter(|&n| n != index)
            .map(|n| if n > index { n - 1 } else { n });
    }

    pub fn swap(&mut self, a: usize, b: usize) {
        if a >= self.options.len() || b >= self.options.len() {
            return;
        }
        self.options.swap(a, b);
        if self.correct == Some(a) {
            self.correct = Some(b);
        } else if self.correct == Some(b) {
            self.correct = Some(a);
        }
    }

    pub fn drag_to(&mut self, target: usize) {
        let Some(from) = self.dragging else { return };
        if [from, target]
            .iter()
            .any(|&i| self.options.get(i).is_none_or(|s| s.trim().is_empty()))
        {
            return;
        }
        for i in from..target {
            self.swap(i, i + 1);
        }
        for i in (target..from).rev() {
            self.swap(i, i + 1);
        }
        self.dragging = Some(target);
    }

    fn request(&self, room: i64) -> Result<Value, &'static str> {
        let question = self.question.trim();
        if question.is_empty() || question.chars().count() > 256 || question.contains('\0') {
            return Err("请填写问题，最多 256 个字符");
        }
        let mut choices = Vec::new();
        let mut correct = 0;
        let quiz = self.mode == Mode::Quiz;
        for (index, label) in self.options.iter().enumerate() {
            let label = label.trim();
            if label.is_empty() {
                continue;
            }
            if label.chars().count() > 80 || label.contains('\0') {
                return Err("每项最多 80 个字符，不能包含空字符");
            }
            if choices.contains(&label) {
                return Err("选项不能重复");
            }
            choices.push(label);
            if quiz && self.correct == Some(index) {
                correct = choices.len();
            }
        }
        if choices.len() < 2 {
            return Err("请至少填写两个选项");
        }
        if quiz && correct == 0 {
            return Err("请选择正确答案");
        }
        let explanation = if quiz { self.explanation.trim() } else { "" };
        if explanation.chars().count() > 200 || explanation.contains('\0') {
            return Err("解析最多 200 个字符，不能包含空字符");
        }
        Ok(
            json!({"conversation":room,"text":question,"poll_options":choices,
            "poll_settings":{"anonymous":!self.named,"multiple":self.mode==Mode::Multiple,
                "correct":correct,"explanation":explanation}}),
        )
    }
}

#[derive(Default)]
pub(super) struct Voters {
    pub members: Vec<Value>,
    pub params: Value,
    pub next: i64,
    pub loading: bool,
    pub refresh: bool,
}

pub(super) fn merge_summary(row: &mut Value, summary: &Value) -> bool {
    if row["content"] != "poll"
        || row["deleted"] == true
        || number(&summary["revision"]) <= number(&row["poll"]["revision"])
    {
        return false;
    }
    row["poll"] = summary.clone();
    true
}

fn public_results(poll: &Value) -> bool {
    poll["anonymous"] == false
        && number(&poll["participants"]) > 0
        && (poll["closed"] == true || number(&poll["selection"]) > 0)
}

fn can_show_voters(message: &Value) -> bool {
    message["content"] == "poll" && message["deleted"] != true && public_results(&message["poll"])
}

fn option(poll: &Value, position: i64) -> &Value {
    items(&poll["options"])
        .iter()
        .find(|opt| opt["position"] == position)
        .unwrap_or(&Value::Null)
}

impl App {
    pub(super) fn update_poll(&mut self, id: i64, summary: &Value) {
        self.page_changes.record_poll(id, summary);
        let Ok(i) = self
            .timeline
            .messages
            .binary_search_by_key(&id, |m| number(&m["id"]))
        else {
            return;
        };
        let row = &mut self.timeline.messages[i];
        let watching = self.page == Page::Voters && self.voters.params["message"] == id;
        let choice = number(&self.voters.params["choice"]);
        // 单次投票没有改变该选项票数时，已加载的投票人和分页位置仍然有效。
        let unchanged = watching
            && number(&row["poll"]["revision"]).checked_add(1) == summary["revision"].as_i64()
            && option(&row["poll"], choice)["votes"] == option(summary, choice)["votes"];
        if merge_summary(row, summary) && watching {
            if !can_show_voters(row) {
                self.voters = Voters::default();
                self.page = Page::Chat;
            } else if !unchanged {
                if self.voters.loading {
                    self.voters.refresh = true;
                } else {
                    self.load_voters(self.voters.params.clone());
                }
            }
        }
    }

    pub(super) fn load_voters(&mut self, params: Value) {
        let message = find(&self.timeline.messages, number(&params["message"]));
        if params["conversation"] != self.timeline.id || !can_show_voters(message) {
            return;
        }
        if params["after"].is_null() {
            self.voters = Voters {
                params: params.clone(),
                ..Default::default()
            };
            self.page = Page::Voters;
        } else if !self.voters.matches(&params) || self.voters.loading {
            return;
        }
        self.voters.loading = self.submit(Command::Call("get_poll_voters", params));
    }

    pub(super) fn toggle_vote(&mut self, message: i64, position: i64) {
        let poll = &find(&self.timeline.messages, message)["poll"];
        if self.pending_votes.contains(&message)
            || poll["multiple"] != true
            || poll["closed"] == true
            || number(&poll["selection"]) != 0
            || !(1..=10).contains(&position)
            || option(poll, position).is_null()
        {
            return;
        }
        let choices = self.timeline.votes.entry(message).or_default();
        *choices ^= 1 << (position - 1);
        if *choices == 0 {
            self.timeline.votes.remove(&message);
        }
    }

    pub(super) fn submit_vote(&mut self, params: Value) {
        let message = number(&params["message"]);
        let poll = &find(&self.timeline.messages, message)["poll"];
        let retract = params["choices"] == 0;
        if !self.connected
            || params["conversation"] != self.timeline.id
            || self.pending_votes.contains(&message)
            || !poll.is_object()
            || poll["closed"] == true
            || retract != (number(&poll["selection"]) != 0)
            || retract && poll["quiz"] == true
        {
            return;
        }
        if self.submit(Command::Call("vote_poll", params)) {
            self.pending_votes.push_back(message);
        }
    }

    pub(super) fn sync_voters(&mut self) {
        self.timeline.votes.retain(|&id, _| {
            let message = find(&self.timeline.messages, id);
            let poll = &message["poll"];
            message["deleted"] != true
                && poll["multiple"] == true
                && poll["closed"] != true
                && number(&poll["selection"]) == 0
        });
        if self.page == Page::Voters
            && !can_show_voters(find(
                &self.timeline.messages,
                number(&self.voters.params["message"]),
            ))
        {
            self.voters = Voters::default();
            self.page = Page::Chat;
        }
    }

    pub(super) fn can_publish_poll(&self) -> bool {
        let room = self.timeline.id;
        self.data.permissions_synced
            && self.can_post_to(room)
            && matches!(self.access(room), Access::Group | Access::ChannelOwner)
    }

    pub(super) fn poll(&self) -> Ui<'_> {
        let p = &self.form.poll;
        let mut options = column![
            input("投票问题（最多 256 个字符）", &p.question, Field::Question),
            hint("填写 2 至 10 个不同的选项，每项最多 80 个字符。"),
        ]
        .spacing(10);
        for (i, label) in p
            .options
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(""))
            .take(10)
            .enumerate()
        {
            let filled = !label.trim().is_empty();
            let mut handle = mouse_area(
                text(if filled { "↕" } else { "" })
                    .width(22)
                    .align_x(Center),
            );
            if filled {
                handle =
                    handle
                        .on_press(Action::DragOption(i))
                        .interaction(if p.dragging == Some(i) {
                            iced::mouse::Interaction::Grabbing
                        } else {
                            iced::mouse::Interaction::Grab
                        });
            }
            let mut line = row![
                handle,
                input(&format!("选项 {}", i + 1), label, Field::PollOption(i))
            ]
            .align_y(Center)
            .spacing(6);
            if i < p.options.len() {
                if i > 0 {
                    line = line.push(link("上移", Action::SwapOptions(i, i - 1)));
                }
                if i + 1 < p.options.len() {
                    line = line.push(link("下移", Action::SwapOptions(i, i + 1)));
                }
                line = line.push(link("删除", Action::RemoveOption(i)));
                if p.mode == Mode::Quiz && !label.trim().is_empty() {
                    line = line.push(link(
                        if p.correct == Some(i) {
                            "✓ 正确答案"
                        } else {
                            "设为答案"
                        },
                        Action::Correct(i),
                    ));
                }
            }
            let mut area = mouse_area(line);
            if filled && p.dragging.is_some() {
                area = area.on_enter(Action::MoveOption(i));
            }
            options = options.push(area);
        }
        let mut modes = row![].spacing(8).align_y(Center);
        for (mode, label) in [
            (Mode::Single, "单选"),
            (Mode::Multiple, "多选"),
            (Mode::Quiz, "问答"),
        ] {
            modes = modes.push(if p.mode == mode {
                btn(label, Action::PollMode(mode))
            } else {
                link(label, Action::PollMode(mode))
            });
        }
        options = options.push(modes.push(space::horizontal()).push(link(
            if p.named {
                "实名 · 改为匿名"
            } else {
                "匿名 · 改为实名"
            },
            Action::PollNamed,
        )));
        if p.mode == Mode::Quiz {
            options = options.push(input(
                "答案解析（可选）",
                &p.explanation,
                Field::Explanation,
            ));
        }
        if !self.can_publish_poll() {
            options = options.push(hint(if self.connected && self.data.permissions_synced {
                "当前会话无法发布投票，内容已保留。"
            } else {
                "内容已保留，重连并确认发言权限后可发布。"
            }));
        } else {
            options = options.push(match p.request(self.timeline.id) {
                Ok(params) => btn("发布投票", Action::Post(params)),
                Err(reason) => hint(reason),
            });
        }
        iced::widget::container(options)
            .padding(18)
            .width(Fill)
            .style(|theme| panel(surface(theme), 12.))
            .into()
    }

    pub(super) fn ballot(&self, id: i64, poll: &Value) -> Ui<'_> {
        let mut options = column![].spacing(5);
        let closed = poll["closed"] == true;
        let current = number(&poll["selection"]);
        let quiz = poll["quiz"] == true;
        let multiple = poll["multiple"] == true;
        let writable = self.connected && !closed && !self.pending_votes.contains(&id);
        let selected = if current == 0 && !closed {
            self.timeline.votes.get(&id).copied().unwrap_or_default()
        } else {
            current
        };
        let room = self.timeline.id;
        for opt in items(&poll["options"]) {
            let position = number(&opt["position"]);
            if !(1..=10).contains(&position) {
                continue;
            }
            let bit = 1_i64 << (position - 1);
            let mut title = format!(
                "{} {}",
                if selected & bit != 0 { "✓" } else { "○" },
                string(&opt["label"])
            );
            if closed || current != 0 {
                title.push_str(&format!("　{} 票", number(&opt["votes"])))
            }
            if poll["correct"] == position {
                title.push_str("　正确答案")
            }
            let choice = if !writable || current != 0 {
                hint(title)
            } else if multiple {
                link(title, Action::ToggleVote(id, position))
            } else {
                rpc(
                    title,
                    "vote_poll",
                    json!({"conversation":room,"message":id,"choices":bit}),
                )
            };
            let mut line = row![choice].spacing(6).align_y(Center);
            if public_results(poll) && number(&opt["votes"]) > 0 {
                line = line.push(rpc(
                    "查看投票人",
                    "get_poll_voters",
                    json!({"conversation":room,"message":id,"choice":position}),
                ));
            }
            options = options.push(line);
        }
        let count = number(&poll["participants"]);
        options = options.push(hint(format!(
            "{} 人参与　{}",
            count,
            if closed {
                "已结束"
            } else if poll["anonymous"] == true {
                "匿名"
            } else {
                "实名"
            }
        )));
        if writable && multiple && current == 0 && selected != 0 {
            options = options.push(rpc(
                "提交投票",
                "vote_poll",
                json!({"conversation":room,"message":id,"choices":selected}),
            ));
        }
        if writable && !quiz && current != 0 {
            options = options.push(rpc(
                "撤回投票",
                "vote_poll",
                json!({"conversation":room,"message":id,"choices":0}),
            ))
        }
        if !string(&poll["explanation"]).is_empty() {
            options = options.push(hint(string(&poll["explanation"])))
        }
        options.into()
    }

    pub(super) fn voters(&self) -> Ui<'_> {
        let page = &self.voters;
        let message = find(&self.timeline.messages, number(&page.params["message"]));
        let selected = option(&message["poll"], number(&page.params["choice"]));
        let mut members = column![
            heading(string(&message["text"])),
            hint(format!(
                "{} · {} 票",
                string(&selected["label"]),
                number(&selected["votes"])
            ))
        ]
        .spacing(10);
        if page.members.is_empty() && !page.loading {
            members = members.push(hint("暂无投票人"))
        }
        for u in &page.members {
            members = members.push(
                row![self.avatar(name(u), number(&u["id"]), false), text(name(u))]
                    .align_y(Center)
                    .spacing(10),
            );
        }
        if page.loading {
            members = members.push(hint("正在加载投票人…"));
        } else if page.next > 0 {
            let mut params = page.params.clone();
            params["after"] = page.next.into();
            members = members.push(rpc("加载更多", "get_poll_voters", params));
        }
        members.into()
    }
}

impl Voters {
    pub(super) fn matches(&self, params: &Value) -> bool {
        params["conversation"] == self.params["conversation"]
            && params["message"] == self.params["message"]
            && params["choice"] == self.params["choice"]
            && number(&params["after"]) == self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_choices_are_local_until_submitted_and_follow_the_voters_own_ballot() {
        let mut app = App::default();
        app.timeline.id = 3;
        let summary = |revision, selection| {
            json!({"revision":revision,"multiple":true,"selection":selection,
            "options":[{"position":1},{"position":2},{"position":3}]})
        };
        app.timeline.messages = vec![json!({"id":42,"content":"poll","poll":summary(1,0)})];
        for i in [1, 2, 3, 2] {
            let _ = app.update(Action::ToggleVote(42, i));
        }
        assert_eq!(app.timeline.votes[&42], 5);
        assert_eq!(app.timeline.messages[0]["poll"]["selection"], 0);
        for (revision, selection) in [(2, 0), (3, 2), (4, 0)] {
            let _ = app.update(Action::Event(Event::Notification(
                "poll_updated".into(),
                json!({
                    "conversation":3,"message":42,"summary":summary(revision,selection)
                }),
            )));
            assert_eq!(
                app.timeline.votes.get(&42).copied(),
                (revision == 2).then_some(5)
            );
        }
    }

    #[test]
    fn quiz_follows_reordered_answers_and_preserves_punctuation() {
        let mut app = App::default();
        let _ = app.update(Action::PollMode(Mode::Quiz));
        let _ = app.update(Action::Input(Field::Question, " 时间？ ".into()));
        for (i, label) in ["周一，9:00", "周三", "周五, 13:00 | 14:00"]
            .iter()
            .enumerate()
        {
            let _ = app.update(Action::Input(Field::PollOption(i), label.to_string()));
        }
        let _ = app.update(Action::Correct(2));
        let _ = app.update(Action::SwapOptions(1, 2));
        let _ = app.update(Action::RemoveOption(0));
        assert_eq!(
            app.form.poll.request(7).unwrap(),
            json!({
                "conversation":7, "text":"时间？", "poll_options":["周五, 13:00 | 14:00","周三"],
                "poll_settings":{"anonymous":true, "multiple":false,"correct":1,"explanation":""}
            })
        );
        let _ = app.update(Action::Input(Field::PollOption(2), " 周三 ".into()));
        assert!(app.form.poll.request(7).is_err());
        let _ = app.update(Action::Input(Field::PollOption(2), "周四".into()));
        let _ = app.update(Action::RemoveOption(0));
        assert!(app.form.poll.request(7).is_err());
    }

    #[test]
    fn quiz_answer_moves_with_dragged_option_across_other_rows() {
        let mut poll = PollForm {
            options: ["甲", "乙", "丙", ""].map(str::to_owned).into(),
            correct: Some(0),
            dragging: Some(0),
            ..Default::default()
        };
        poll.drag_to(2);
        assert_eq!(poll.options, ["乙", "丙", "甲", ""]);
        assert_eq!(poll.correct, Some(2));
        poll.drag_to(3);
        assert_eq!(poll.correct, Some(2));
        poll.drag_to(0);
        assert_eq!(poll.options, ["甲", "乙", "丙", ""]);
        assert_eq!(poll.correct, Some(0));
    }
}
