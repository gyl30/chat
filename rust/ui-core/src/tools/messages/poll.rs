use super::*;

pub(super) fn create(c: &mut Chat, room: i64) {
    let mut p = Page::new("发起投票");
    p.kind = PageKind::Poll(room);
    let question = p.field("问题（最多 256 个字符）", "");
    p.note(
        "填写 2 至 10 个不同的选项",
        "每项最多 80 个字符，请按顺序填写。",
    );
    let fields: Vec<_> = (1..=10).map(|i| p.field(format!("选项 {i}"), "")).collect();
    let correct = p.field("测验正确选项的序号（普通投票留空）", "");
    let explanation = p.field("测验解析（选填，最多 200 个字符）", "");
    for (label, anonymous, multiple) in [
        ("匿名单选或测验", true, false),
        ("匿名多选", true, true),
        ("实名单选或测验", false, false),
        ("实名多选", false, true),
    ] {
        let fields = fields.clone();
        p.button(label, if anonymous {""} else {"参与者可查看每项的投票人"}, move |c,f| {
            let question = f[question].trim();
            if !valid(question, 256) {
                return c.tool_error("请填写有效的问题");
            }
            let mut options = Vec::new();
            for (i, &field) in fields.iter().enumerate() {
                let value = f[field].trim();
                if value.is_empty() { continue; }
                if i != options.len() || !valid(value,80) || options.contains(&value) {
                    return c.tool_error("请按顺序填写不重复的选项，每项最多 80 个字符");
                }
                options.push(value);
            }
            if options.len() < 2 {
                return c.tool_error("请至少填写两个选项");
            }
            let answer = f[correct].trim();
            let correct = if answer.is_empty() {
                0
            } else if let Some(n) = answer.parse::<usize>().ok().filter(|n| !multiple && (1..=options.len()).contains(n)) {
                n
            } else {
                return c.tool_error("测验仅支持单选，请填写有效的正确选项序号");
            };
            let explanation = f[explanation].trim();
            if !explanation.is_empty() && (correct == 0 || !valid(explanation,200)) {
                return c.tool_error("只有测验可填写解析，最多 200 个字符");
            }
            compose::send(c, json!({"conversation":room,"text":question,"poll_options":options,
                "poll_settings":{"anonymous":anonymous,"multiple":multiple,"correct":correct,"explanation":explanation}}));
        });
    }
    c.show_tool(p);
}

fn valid(s: &str, limit: usize) -> bool {
    !s.is_empty() && !s.contains('\0') && s.chars().count() <= limit
}

pub(super) fn voters_changed(old: &Value, summary: &Value, choice: i64) -> bool {
    let votes = |poll: &Value| {
        list(&poll["options"])
            .iter()
            .find(|o| o["position"] == choice)
            .map(|o| number(&o["votes"]))
    };
    number(&old["revision"]).checked_add(1) != summary["revision"].as_i64()
        || votes(old) != votes(summary)
}

impl Target {
    pub(super) fn poll(self, c: &mut Chat) {
        c.tool_request("get_poll", self.params(), move |c, r| {
            self.show_ballot(c, &r, false);
        });
    }

    fn show_ballot(self, c: &mut Chat, r: &Value, replace: bool) {
        c.update_activity(self.room, self.id, r);
        let activity = self.activity(c, r);
        let Some(summary) = activity.poll.as_ref() else {
            return c.tool_error("投票不可用");
        };
        let selected = number(&summary["selection"]);
        let page = MessagePage {
            target: self,
            activity,
            content: Content::Ballot {
                question: text(&r["question"]).into(),
                can_close: r["can_close"] == true,
                selected,
            },
        };
        show_page(c, page.render(c), replace);
    }

    pub(super) fn ballot(
        self,
        question: &Arc<str>,
        can_close: bool,
        selected: i64,
        activity: &Activity,
    ) -> Page {
        let Some(summary) = activity.poll.as_ref() else {
            return Page::new("投票已不可用");
        };
        let closed = summary["closed"] == true;
        let quiz = summary["quiz"] == true;
        let multiple = summary["multiple"] == true;
        let anonymous = summary["anonymous"] == true;
        let previous = number(&summary["selection"]);
        let reveal = closed || previous != 0;
        let can_vote = !(closed || (quiz && previous != 0));
        let kind = if quiz {
            "测验"
        } else if multiple {
            "多选"
        } else {
            "单选"
        };
        let privacy = if anonymous { "匿名" } else { "实名" };
        let status = if closed { "已结束" } else { "进行中" };
        let mut p = Page::new("投票与结果");
        p.note(
            question.as_ref(),
            format!(
                "{privacy}{kind} · {status} · {} 人参与",
                number(&summary["participants"])
            ),
        );
        if quiz && !reveal {
            p.note("仅可作答一次", "提交后不能更改或撤回");
        }
        for v in list(&summary["options"]) {
            let position = number(&v["position"]);
            if !(1..=10).contains(&position) {
                continue;
            }
            let bit = 1_i64 << (position - 1);
            let chosen = if selected & bit != 0 { "✓ " } else { "" };
            let answer = if summary["correct"] == position {
                " · 正确答案"
            } else {
                ""
            };
            let label = format!("{chosen}{position}. {}{answer}", text(&v["label"]));
            let votes = if reveal {
                format!("{} 票", number(&v["votes"]))
            } else {
                String::new()
            };
            if can_vote {
                let updated = if multiple { selected ^ bit } else { bit };
                let next = MessagePage {
                    target: self,
                    activity: activity.clone(),
                    content: Content::Ballot {
                        question: question.clone(),
                        can_close,
                        selected: updated,
                    },
                };
                p.button(label, votes, move |c, _| {
                    c.replace_tool(next.clone().render(c))
                });
            } else {
                p.note(label, votes);
            }
            if reveal && !anonymous && number(&v["votes"]) > 0 {
                p.button(
                    format!("查看选项 {position} 的投票人"),
                    "",
                    move |c, _| self.voters(c, position, 0),
                );
            }
        }
        if !text(&summary["explanation"]).is_empty() {
            p.note("解析", text(&summary["explanation"]));
        }
        if can_vote && selected != 0 && selected != previous {
            p.button("提交投票", "", move |c, _| self.vote(c, selected));
        }
        if can_vote && previous != 0 {
            p.button("撤回投票", "", move |c, _| self.vote(c, 0));
        }
        if !closed && can_close {
            p.danger("结束投票", "", move |c, _| {
                c.confirm(
                    "结束投票？",
                    "结束后所有人都无法再投票。",
                    move |c| {
                        c.tool_request("close_poll", self.params(), move |c, r| {
                            c.update_activity(self.room, self.id, &r);
                            c.tool_done("投票已结束");
                        })
                    },
                )
            });
        }
        p
    }

    fn vote(self, c: &mut Chat, choices: i64) {
        let mut params = self.params();
        params["choices"] = choices.into();
        c.tool_request("vote_poll", params, move |c, r| {
            self.show_ballot(c, &r, true);
        });
    }

    pub(super) fn voters(self, c: &mut Chat, choice: i64, after: i64) {
        let page = move || {
            let mut p = Page::new(format!("选项 {choice} 的投票人"));
            p.kind = PageKind::Voters(choice);
            p
        };
        if after == 0 {
            let replace = matches!(
                c.tools.history.last().map(|p| &p.kind),
                Some(PageKind::Voters(_))
            );
            show_page(c, page(), replace);
        }
        let mut params = self.params();
        params["choice"] = choice.into();
        params["after"] = after.into();
        c.tool_request("get_poll_voters", params, move |c, r| {
            let mut p = page();
            for member in list(&r["members"]) {
                p.note(author(member), format!("@{}", text(&member["username"])));
            }
            let next = number(&r["next"]);
            if next > after {
                p.button("下一页", "", move |c, _| self.voters(c, choice, next));
            }
            c.replace_tool(p);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_restores_only_the_original_rooms_poll_and_rechecks_permission() {
        let mut c = Chat::default();
        c.state.user = 1;
        c.state.online = true;
        c.state.active = 8;
        c.state
            .rooms
            .push(Room::parse(&json!({"kind":"group","id":8})).unwrap());
        create(&mut c, 8);
        let generation = c.state.tools.generation;
        for (index, text) in [(0, "哪天？"), (2, "周一"), (3, "周二")] {
            c.dispatch(Action::ToolInput {
                generation,
                index,
                text: text.into(),
            });
        }
        c.event(Event::Offline);
        assert!(c.state.tools.title.is_empty());
        c.state.online = true;
        c.state.rooms[0].posting = Posting::ReadOnly;
        c.restore_poll();
        assert_eq!(c.state.tools.rows[0].detail, "哪天？");
        assert_eq!(c.state.tools.rows[3].detail, "周二");
        let index = c
            .state
            .tools
            .rows
            .iter()
            .position(|r| r.label == "匿名单选或测验")
            .unwrap() as i32;
        c.dispatch(Action::ToolClick {
            generation: c.state.tools.generation,
            index,
        });
        assert_eq!(c.state.tools.error, "当前会话无法发言");
        c.event(Event::Offline);
        c.state.online = true;
        c.state.active = 9;
        c.restore_poll();
        assert!(c.state.tools.title.is_empty());
    }
}
