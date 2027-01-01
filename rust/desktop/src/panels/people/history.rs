use super::*;
use crate::records::shared::Category;
use std::time::Duration;

const KINDS: [Category; 3] = Category::ALL;
const REFRESH: Duration = Duration::from_millis(60);
const RETRY: Duration = Duration::from_secs(1);

/// 群资料和从群成员打开的个人资料会同时显示，各自保留共享内容入口。
pub(crate) struct History {
    owner: Dialog,
    room: i64,
    turn: u64,
    head: [i64; KINDS.len()],
    scheduled: bool,
}

impl History {
    fn entries(&self) -> impl Iterator<Item = (Category, Dialog)> {
        KINDS.into_iter().zip(self.head).filter_map(|(kind, head)| {
            (head > 0).then_some((kind, Dialog::Shared(self.room, kind)))
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Refresh(u64),
    Ask(u64, usize),
    Found(u64, usize, Answer),
}

impl App {
    pub(super) fn probe_history(&mut self, owner: Dialog, room: i64) -> Task<Action> {
        self.people
            .histories
            .retain(|history| history.owner != owner && self.dialogs.contains(&history.owner));
        if room == 0 {
            return Task::none();
        }
        let turn = self.people.next_turn();
        self.people.histories.push(History {
            owner,
            room,
            turn,
            head: [0; KINDS.len()],
            scheduled: false,
        });
        self.query_history(room, turn)
    }

    fn query_history(&mut self, room: i64, turn: u64) -> Task<Action> {
        Task::batch((0..KINDS.len()).map(|kind| self.ask_history(room, turn, kind)))
    }

    fn ask_history(&mut self, room: i64, turn: u64, kind: usize) -> Task<Action> {
        if !self.connected {
            return Task::none();
        }
        self.ask(
            "get_messages",
            json!({"conversation":room,"limit":1,"category":KINDS[kind].key()}),
            move |result| PeopleAction::History(Event::Found(turn, kind, result)),
        )
    }

    pub(super) fn history_update(&mut self, event: Event) -> Task<Action> {
        let (Event::Refresh(turn) | Event::Ask(turn, _) | Event::Found(turn, ..)) = event;
        let Some(history) = self
            .people
            .histories
            .iter_mut()
            .find(|history| history.turn == turn && self.dialogs.contains(&history.owner))
        else {
            return Task::none();
        };
        let room = history.room;
        match event {
            Event::Refresh(_) => {
                history.scheduled = false;
                self.query_history(room, turn)
            }
            Event::Ask(_, kind) => self.ask_history(room, turn, kind),
            Event::Found(_, kind, Ok(page)) => {
                history.head[kind] = items(&page["messages"])
                    .first()
                    .map_or(0, |message| number(&message["id"]));
                Task::none()
            }
            Event::Found(_, kind, Err(_)) => {
                Task::perform(async { tokio::time::sleep(RETRY).await }, move |()| {
                    PeopleAction::History(Event::Ask(turn, kind)).into()
                })
            }
        }
    }

    pub(super) fn history_changed(&mut self, method: &str, params: &Value) -> Task<Action> {
        let room = number(&params["conversation"]);
        let Some(index) = self
            .people
            .histories
            .iter()
            .position(|history| history.room == room && self.dialogs.contains(&history.owner))
        else {
            return Task::none();
        };
        let history = &mut self.people.histories[index];
        match method {
            "conversation" if params["removed"] == true => {
                self.people.histories.remove(index);
                return Task::none();
            }
            "conversation_view" if params["action"] == "clear" => {
                for head in &mut history.head {
                    if *head <= number(&params["through"]) {
                        *head = 0;
                    }
                }
            }
            "message" | "message_updated" => {}
            _ => return Task::none(),
        }
        if history.scheduled {
            return Task::none();
        }
        let turn = self.people.next_turn();
        let history = &mut self.people.histories[index];
        history.turn = turn;
        history.scheduled = true;
        Task::perform(async { tokio::time::sleep(REFRESH).await }, move |()| {
            PeopleAction::History(Event::Refresh(turn)).into()
        })
    }

    pub(super) fn history_connection(&mut self, connected: bool) -> Task<Action> {
        let open = std::mem::take(&mut self.people.histories);
        Task::batch(open.into_iter().map(|mut history| {
            if !self.dialogs.contains(&history.owner) {
                return Task::none();
            }
            if connected {
                self.probe_history(history.owner, history.room)
            } else {
                history.turn = self.people.next_turn();
                history.head.fill(0);
                history.scheduled = false;
                self.people.histories.push(history);
                Task::none()
            }
        }))
    }

    pub(super) fn history_entries(&self, owner: Dialog) -> Vec<Ui<'_>> {
        let height = match owner {
            Dialog::User(_) => kit::Kit::PROFILE_ENTRY_HEIGHT,
            _ => kit::Kit::ENTRY_HEIGHT,
        };
        self.people
            .histories
            .iter()
            .find(|history| history.owner == owner)
            .into_iter()
            .flat_map(History::entries)
            .map(|(kind, target)| {
                self.kit()
                    .entry(Line {
                        chevron: false,
                        ..Line::new(kind.glyph(), kind.label(), Some(Action::Show(target)))
                    })
                    .height(height)
                    .into()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(app: &mut App, turn: u64, kind: usize, id: i64) {
        let page = json!({"messages":[{"id":id}]});
        let _ = app.history_update(Event::Found(turn, kind, Ok(page)));
    }

    #[test]
    fn member_profile_and_group_keep_their_own_shared_categories() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"kind":"group","username":"开发"}),
            json!({"id":8,"kind":"direct","user":2}),
        ];
        let _ = app.show(Dialog::Room(7));
        let group = app.people.histories[0].turn;
        let _ = app.show(Dialog::User(2));
        let profile = app.people.histories[1].turn;
        found(&mut app, profile, 1, 89);
        found(&mut app, group, 2, 42);
        let entries =
            |app: &App, index: usize| app.people.histories[index].entries().collect::<Vec<_>>();
        assert_eq!(
            entries(&app, 1),
            vec![(Category::Files, Dialog::Shared(8, Category::Files))]
        );
        app.pop_dialog();
        found(&mut app, profile, 0, 88);
        assert_eq!(entries(&app, 1).len(), 1);
        assert_eq!(
            entries(&app, 0),
            vec![(Category::Links, Dialog::Shared(7, Category::Links))]
        );
        let _ = app.show(entries(&app, 0)[0].1.clone());
        assert_eq!(app.dialog(), Some(&Dialog::Shared(7, Category::Links)));
    }

    #[test]
    fn clearing_history_rejects_earlier_replies_and_preserves_newer_entries() {
        let mut app = App::default();
        app.push_dialog(Dialog::Room(7));
        let _ = app.probe_history(Dialog::Room(7), 7);
        let turn = app.people.histories[0].turn;
        found(&mut app, turn, 0, 10);
        found(&mut app, turn, 1, 11);
        let clear = json!({"conversation":7,"action":"clear","through":10});
        let _ = app.history_changed("conversation_view", &clear);
        found(&mut app, turn, 2, 9);
        assert_eq!(app.people.histories[0].head, [0, 11, 0]);
        let _ = app.history_connection(false);
        assert_eq!(app.people.histories[0].head, [0, 0, 0]);
    }
}
