use super::*;
use iced::widget::column;

const TOKEN: &str = "join-token";
const TOKEN_LENGTH: usize = 8;
/// 不含容易看错的字符。
const TOKEN_LETTERS: &str = "23456789ABCDEFGHJKMNPQRSTUVWXYZ";

#[derive(Default)]
pub(crate) struct Join {
    turn: u64,
    text: String,
    problem: String,
    pending: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Input(String),
    Submit,
    Finished(u64, Answer),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        PeopleAction::Join(event).into()
    }
}

/// 允许小写、空白和连字符，返回服务器使用的写法。
fn normalize(text: &str) -> Option<String> {
    let token: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n' | '-'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (token.chars().count() == TOKEN_LENGTH && token.chars().all(|c| TOKEN_LETTERS.contains(c)))
        .then_some(token)
}

/// 显示时四个一组。
pub(super) fn format_token(token: &str) -> String {
    match token.split_at_checked(TOKEN_LENGTH / 2) {
        Some((head, tail)) if !tail.is_empty() => format!("{head}-{tail}"),
        _ => token.into(),
    }
}

impl App {
    pub(super) fn open_join(&mut self) -> Task<Action> {
        self.people.join = Join::default();
        operation::focus(TOKEN)
    }

    pub(super) fn join_offline(&mut self) {
        if self.people.join.pending {
            self.people.join.pending = false;
            self.people.join.problem = "连接已断开，请重连后再试".into();
        }
    }

    pub(super) fn join_update(&mut self, event: Event) -> Task<Action> {
        let select = || operation::focus(TOKEN).chain(operation::select_all(TOKEN));
        let state = &mut self.people.join;
        match event {
            Event::Input(text) => {
                state.text = text;
                state.problem.clear();
            }
            Event::Submit if state.pending || state.text.trim().is_empty() => {}
            Event::Submit if !self.connected => {
                state.problem = "连接已断开，请重连后再试".into();
            }
            Event::Submit => {
                let Some(token) = normalize(&state.text) else {
                    state.problem = "无效的邀请码".into();
                    return select();
                };
                state.pending = true;
                state.problem.clear();
                let turn = self.people.next_turn();
                self.people.join.turn = turn;
                return self.ask("join_group", json!({"token":token}), move |result| {
                    PeopleAction::Join(Event::Finished(turn, result))
                });
            }
            Event::Finished(turn, result) => {
                let shown = turn == state.turn && self.dialogs.contains(&Dialog::JoinGroup);
                if shown {
                    self.people.join.pending = false;
                }
                match result {
                    Ok(group) => {
                        if shown {
                            self.remove_dialog(&Dialog::JoinGroup);
                        }
                        return self.joined(&group);
                    }
                    Err(reason) if shown => {
                        self.people.join.problem = reason;
                        return select();
                    }
                    Err(_) => {}
                }
            }
        }
        Task::none()
    }

    fn joined(&mut self, group: &Value) -> Task<Action> {
        let title = string(&group["title"]);
        if group["state"] == "pending" {
            self.notify(format!("已申请加入 {title}，等待管理员处理"));
            return Task::none();
        }
        let message = if group["state"] == "member" {
            format!("你已是 {title} 的成员")
        } else {
            format!("已加入 {title}")
        };
        let task = self.open(number(&group["conversation"]), None);
        self.notify(message);
        task
    }

    pub(super) fn join_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.people.join;
        let sizes = &kit.metrics().dialog;
        let side = f32::from(sizes.padding);
        let mut field = kit
            .input_sized("粘贴或输入邀请码", &state.text, Size::Large)
            .id(TOKEN)
            .with(|input| input.align_x(Center));
        if !state.pending {
            field = field
                .on_input(|text| Event::Input(text).into())
                .on_submit(Event::Submit.into());
        }
        let ready = !state.pending && !state.text.trim().is_empty();
        let problem = kit
            .text(state.problem.as_str(), Size::Small)
            .color(rgb(kit.colors().danger));
        let submit = if state.pending {
            "正在加入…"
        } else {
            "加入"
        };
        let body = column![
            kit.intro(
                icon!("link"),
                "用邀请码加入群聊",
                "邀请码由群主或管理员分享给你",
                false
            ),
            field,
            container(problem)
                .center_x(Fill)
                .height(kit.line(Size::Small)),
            kit.button_row(vec![
                kit.button("取消", Look::Plain)
                    .on_press(Action::Close)
                    .into(),
                kit.button(submit, Look::Primary)
                    .on_press_maybe(ready.then_some(Event::Submit.into()))
                    .into(),
            ])
        ]
        .spacing(f32::from(sizes.spacing))
        .padding(iced::Padding::from([0., side]).bottom(side));
        kit.dialog("加入群聊", sizes.narrow_width, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_accept_the_ways_people_paste_them() {
        for text in ["PZCSGSA3", "pzcs-gsa3", " PZCS GSA3\n", "p-z\tcsgsa3"] {
            assert_eq!(normalize(text).as_deref(), Some("PZCSGSA3"));
        }
        for text in [
            "",
            "PZCS-GSA",
            "PZCS-GSA33",
            "PZCS-GSA0",
            "PZCS-GSAI",
            "邀请码邀请码邀请",
        ] {
            assert_eq!(normalize(text), None, "{text}");
        }
        assert_eq!(format_token("PZCSGSA3"), "PZCS-GSA3");
        assert_eq!(format_token(""), "");
    }
}
