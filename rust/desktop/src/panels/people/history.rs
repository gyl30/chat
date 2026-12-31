use super::*;

/// 资料页中按类型进入聊天记录的入口。
const KINDS: [(&str, &str); 3] = [("images", "图片"), ("files", "文件"), ("links", "链接")];
const RETRY: std::time::Duration = std::time::Duration::from_secs(1);

/// 一个会话里有没有图片、文件和链接，没有的类型不显示入口。
#[derive(Default)]
pub(crate) struct History {
    turn: u64,
    room: i64,
    present: [bool; KINDS.len()],
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Ask(u64, usize),
    Found(u64, usize, Answer),
}

impl App {
    /// 查询会话中的三类内容。会话编号为 0 时只清空原有结果。
    pub(super) fn probe_history(&mut self, room: i64) -> Task<Action> {
        let turn = self.people.next_turn();
        let known = &self.people.history;
        let present = if known.room == room {
            known.present
        } else {
            Default::default()
        };
        self.people.history = History {
            turn,
            room,
            present,
        };
        if room == 0 {
            return Task::none();
        }
        Task::batch((0..KINDS.len()).map(|kind| self.ask_history(turn, kind)))
    }

    fn ask_history(&mut self, turn: u64, kind: usize) -> Task<Action> {
        if !self.connected {
            return Task::none();
        }
        let room = self.people.history.room;
        self.ask(
            "get_messages",
            json!({"conversation":room,"limit":1,"category":KINDS[kind].0}),
            move |result| PeopleAction::History(Event::Found(turn, kind, result)),
        )
    }

    pub(super) fn history_update(&mut self, event: Event) -> Task<Action> {
        let (Event::Ask(turn, _) | Event::Found(turn, ..)) = event;
        if turn != self.people.history.turn {
            return Task::none();
        }
        match event {
            Event::Ask(turn, kind) => self.ask_history(turn, kind),
            Event::Found(_, kind, Ok(page)) => {
                self.people.history.present[kind] = !items(&page["messages"]).is_empty();
                Task::none()
            }
            Event::Found(turn, kind, Err(_)) => {
                Task::perform(tokio::time::sleep(RETRY), move |()| {
                    PeopleAction::History(Event::Ask(turn, kind)).into()
                })
            }
        }
    }

    pub(super) fn history_changed(&mut self, method: &str, params: &Value) -> Task<Action> {
        let room = self.people.history.room;
        let open = self
            .dialogs
            .iter()
            .any(|dialog| matches!(dialog, Dialog::User(_) | Dialog::Room(_)));
        if open
            && room != 0
            && params["conversation"] == room
            && matches!(method, "message" | "message_updated" | "conversation_view")
        {
            return self.probe_history(room);
        }
        Task::none()
    }

    pub(super) fn history_entries(&self) -> Vec<Ui<'_>> {
        let history = &self.people.history;
        let icons = [icon!("image"), icon!("file"), icon!("link")];
        KINDS
            .iter()
            .zip(icons)
            .zip(history.present)
            .filter(|(_, present)| *present)
            .map(|(((_, label), icon), _)| {
                let open = Action::Show(Dialog::Shared(history.room));
                self.kit()
                    .entry(Line {
                        chevron: false,
                        ..Line::new(icon, *label, Some(open))
                    })
                    .into()
            })
            .collect()
    }
}
