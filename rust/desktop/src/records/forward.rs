//! 选择转发目标。
use super::{GAP, MARGIN, RecordAction};
use crate::{
    kit::{Face, Kit, Look, Person, Size, icon, press},
    panels::people::Rows,
    view::Ui,
    *,
};
use chat_client::media::Avatar;
use iced::{
    Fill, Pixels, border,
    widget::{column, container, row, space, text::LineHeight},
};

const LIST: &str = "forward-targets";
const SEARCH: &str = "forward-search";
const AVATAR: u16 = 40;
/// 一次最多合并的消息数，由服务器规定。
const MERGED: std::ops::RangeInclusive<usize> = 2..=50;

#[derive(Default)]
pub(crate) struct Forward {
    messages: Vec<i64>,
    query: String,
    merged: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum ForwardAction {
    Query(String),
    /// 搜索框中按回车：选中第一个目标。
    First,
    Select(String),
    Merge(bool),
    Send,
    /// 单聊已经打开，可以转发。
    Opened(Vec<i64>, bool, Result<Value, String>),
}

impl From<ForwardAction> for Action {
    fn from(action: ForwardAction) -> Self {
        Self::Record(RecordAction::Forward(action))
    }
}

/// 会话，或者还没有单聊的好友。
struct Target<'a> {
    room: Option<i64>,
    peer: Option<i64>,
    value: &'a Value,
}

impl Target<'_> {
    fn key(&self) -> String {
        match (self.room, self.peer) {
            (Some(room), _) => format!("forward:room:{room}"),
            (None, peer) => format!("forward:user:{}", peer.unwrap_or_default()),
        }
    }

    fn matches(&self, needle: &str) -> bool {
        ["remark", "nickname", "username"]
            .iter()
            .any(|key| string(&self.value[key]).to_lowercase().contains(needle))
    }
}

impl App {
    pub(super) fn open_forward(&mut self, messages: Vec<i64>) -> Task<Action> {
        self.records.forward = Forward {
            messages: messages.clone(),
            ..Forward::default()
        };
        self.people.current = None;
        self.push_dialog(Dialog::Forward(messages));
        operation::focus(SEARCH)
    }

    /// 可以发言的会话按侧栏顺序，然后是没有单聊的好友。
    fn forward_targets(&self) -> Vec<Target<'_>> {
        let shown = self.data.conversations.iter();
        let shown = shown.filter(|room| room["hidden"] != true);
        let peer = |room: &Value| (room["kind"] == "direct").then(|| number(&room["user"]));
        let known: BTreeSet<i64> = shown.clone().filter_map(peer).collect();
        let rooms = shown
            .filter(|room| self.posting(room).writable())
            .map(|room| Target {
                room: Some(number(&room["id"])),
                peer: peer(room),
                value: room,
            });
        let friends = items(&self.data.contacts["users"])
            .iter()
            .filter(|user| !known.contains(&number(&user["id"])))
            .map(|user| Target {
                room: None,
                peer: Some(number(&user["id"])),
                value: user,
            });
        let needle = self.records.forward.query.trim().to_lowercase();
        rooms
            .chain(friends)
            .filter(|target| target.matches(&needle))
            .collect()
    }

    fn selected_target(&self) -> Option<Target<'_>> {
        let current = self.people.current.as_ref()?;
        let mut targets = self.forward_targets().into_iter();
        targets.find(|target| target.key() == *current)
    }

    /// 仍然可以转发的消息。
    fn forwardable(&self) -> Vec<i64> {
        let sendable = |id: &i64| {
            let message = find(&self.timeline.messages, *id);
            message["content"] == "message" && message["deleted"] != true
        };
        let chosen = &self.records.forward.messages;
        chosen.iter().copied().filter(sendable).collect()
    }

    /// 要转发的消息，合并时少一条也不转发。
    fn complete(&self) -> Option<Vec<i64>> {
        let state = &self.records.forward;
        let ids = self.forwardable();
        let complete = !ids.is_empty() && (!state.merged || ids.len() == state.messages.len());
        complete.then_some(ids)
    }

    pub(super) fn forward_update(&mut self, action: ForwardAction) -> Task<Action> {
        match action {
            ForwardAction::Query(query) => self.records.forward.query = query,
            ForwardAction::First => {
                if let Some(first) = self.forward_targets().first().map(Target::key) {
                    self.people.current = Some(first.clone());
                    return operation::focus(first);
                }
            }
            ForwardAction::Select(key) => self.people.current = Some(key),
            ForwardAction::Merge(merged) => self.records.forward.merged = merged,
            ForwardAction::Send => return self.forward(),
            ForwardAction::Opened(ids, merged, Ok(reply)) => {
                self.post_forwards(number(&reply["conversation"]), &ids, merged);
            }
            ForwardAction::Opened(_, _, Err(reason)) => self.fail(reason),
        }
        Task::none()
    }

    fn forward(&mut self) -> Task<Action> {
        if !self.connected {
            return Task::none();
        }
        let (Some(target), Some(ids)) = (self.selected_target(), self.complete()) else {
            return Task::none();
        };
        let (room, peer) = (target.room, target.peer);
        let merged = self.records.forward.merged;
        self.close_dialogs();
        self.timeline.selected = 0;
        self.timeline.choose(0);
        match room {
            Some(room) => {
                self.post_forwards(room, &ids, merged);
                Task::none()
            }
            None => self.request(
                "open_direct_conversation",
                json!({"user":peer}),
                move |result| ForwardAction::Opened(ids, merged, result).into(),
            ),
        }
    }

    fn post_forwards(&mut self, room: i64, ids: &[i64], merged: bool) {
        if merged {
            self.submit(Command::Send(
                json!({"conversation":room,"bundle":ids}),
                None,
            ));
            return;
        }
        for id in ids {
            self.submit(Command::Send(
                json!({"conversation":room,"forward":id}),
                None,
            ));
        }
    }

    pub(crate) fn forward_rows(&self) -> Rows {
        Rows {
            scroll: LIST,
            search: SEARCH,
            ids: self.forward_targets().iter().map(Target::key).collect(),
        }
    }

    pub(super) fn forward_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let state = &self.records.forward;
        let sizes = &kit.metrics().dialog;
        let width = f32::from(sizes.narrow_width);
        let inner = width - 2. - 2. * MARGIN;
        let search = kit.search("搜索好友、群聊或频道", &state.query, |field| {
            field
                .id(SEARCH)
                .on_input(|query| ForwardAction::Query(query).into())
                .on_submit(ForwardAction::First.into())
        });
        let targets = self.forward_targets();
        let any = !targets.is_empty();
        let list: Ui<'_> = if any {
            let rows = targets
                .into_iter()
                .enumerate()
                .map(|(index, target)| self.target_row(target, inner, index == 0));
            kit.scroll(column(rows))
                .id(LIST)
                .width(Fill)
                .height(Fill)
                .into()
        } else {
            let message = if state.query.trim().is_empty() {
                "暂无可转发的会话"
            } else {
                "未找到转发目标"
            };
            kit.empty_state(Some(icon!("search")), message, "", Vec::new())
        };
        let target = self.selected_target();
        let complete = self.complete();
        let preview = target.as_ref().map(|target| {
            let Some(ids) = &complete else {
                return kit.text("所选消息已不可转发", Size::Body);
            };
            let first = find(&self.timeline.messages, ids[0]);
            let excerpt = kit.elide(
                &selection::copied_text(first)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                Size::Body,
                kit.regular_font(),
                inner - 12.,
            );
            let head = format!("转发给 {} · {} 条消息", name(target.value), ids.len());
            let line = Kit::wrapped_line(kit.px(Size::Body));
            kit.text(format!("{head}\n{excerpt}"), Size::Body)
                .line_height(LineHeight::Absolute(Pixels(line)))
        });
        let modes = (any && MERGED.contains(&state.messages.len())).then(|| {
            row![
                self.mode_button("逐条转发", false),
                self.mode_button("合并转发", true)
            ]
        });
        let ready = self.connected && target.is_some() && complete.is_some();
        let confirm = any.then(|| {
            kit.box_button("确认转发", Look::Primary)
                .on_press_maybe(ready.then_some(ForwardAction::Send.into()))
        });
        let cancel = kit.box_button("取消", Look::Plain).on_press(Action::Close);
        let buttons = row![space::horizontal(), confirm, cancel].spacing(GAP);
        let body = column![search, container(list).height(Fill)]
            .push(preview)
            .push(modes)
            .push(buttons);
        kit.dialog_box(
            column![
                kit.dialog_title("选择转发目标", None),
                body.spacing(GAP).padding(MARGIN).height(Fill)
            ],
            width,
            self.list_height(),
        )
    }

    fn target_row<'a>(&'a self, target: Target<'a>, width: f32, first: bool) -> Ui<'a> {
        let kit = self.kit();
        let label = name(target.value);
        let online = target
            .peer
            .is_some_and(|user| self.data.presence.is_online(user));
        let picture = match (target.peer, target.room) {
            (Some(user), _) => Avatar::User(user),
            (None, room) => Avatar::Group(room.unwrap_or_default()),
        };
        let key = target.key();
        let row = kit
            .person(Person {
                avatar: self.portrait(label, Some(picture), None, AVATAR, Some(17.)),
                avatar_size: AVATAR,
                on_avatar: None,
                name: label.to_owned(),
                about: if online {
                    "在线".into()
                } else {
                    String::new()
                },
                about_color: kit.colors().online,
                online,
                trailing: None,
                height: kit.metrics().list.user_row_height,
                width,
            })
            .on_press(ForwardAction::Select(key.clone()).into())
            .on_enter(ForwardAction::Send.into());
        self.list_row(row, key, first).into()
    }

    fn mode_button(&self, label: &'static str, merged: bool) -> Ui<'static> {
        let kit = self.kit();
        let c = kit.colors();
        let checked = self.records.forward.merged == merged;
        press(container(kit.text(label, Size::Body)).center(Fill))
            .width(Fill)
            .height(f32::from(kit.metrics().control.button) + 2.)
            .on_press(ForwardAction::Merge(merged).into())
            .paint(move |status, focused| {
                let face = kit.face(Look::Plain, status, focused);
                if !checked {
                    return face;
                }
                Face {
                    background: Some(appearance::rgb(c.selected).into()),
                    border: border::rounded(face.border.radius)
                        .width(1)
                        .color(appearance::rgb(c.focus)),
                    ..face
                }
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choosing(messages: Vec<i64>) -> App {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        app.data.permissions_synced = true;
        app.data.conversations = vec![
            json!({"id":7,"kind":"group","username":"工作群"}),
            json!({"id":8,"kind":"channel","username":"公告","speech_role":0}),
            json!({"id":9,"kind":"direct","user":3,"username":"chen","nickname":"陈默"}),
        ];
        app.data.contacts = json!({"users":[
            {"id":3,"username":"chen","nickname":"陈默"},
            {"id":4,"username":"lin","remark":"小林"},
        ]});
        app.timeline.id = 7;
        app.timeline.messages = vec![
            json!({"id":21,"content":"message","text":"甲"}),
            json!({"id":22,"content":"message","text":"乙"}),
        ];
        let _ = app.open_forward(messages);
        app
    }

    fn keys(app: &App) -> Vec<String> {
        app.forward_targets().iter().map(Target::key).collect()
    }

    #[test]
    fn targets_are_writable_rooms_and_friends_without_a_chat() {
        let mut app = choosing(vec![21]);
        assert_eq!(
            keys(&app),
            ["forward:room:7", "forward:room:9", "forward:user:4"]
        );
        let _ = app.forward_update(ForwardAction::Query(" LIN ".into()));
        assert_eq!(keys(&app), ["forward:user:4"]);
    }

    #[test]
    fn merging_needs_every_message_and_a_target() {
        let mut app = choosing(vec![21, 22]);
        assert!(app.selected_target().is_none());
        let _ = app.forward_update(ForwardAction::First);
        assert_eq!(app.selected_target().unwrap().room, Some(7));
        app.timeline.messages[0]["deleted"] = true.into();
        assert_eq!(app.complete(), Some(vec![22]));
        let _ = app.forward_update(ForwardAction::Merge(true));
        assert_eq!(app.complete(), None);
        let _ = app.forward_update(ForwardAction::Send);
        assert!(!app.in_chat());
    }
}
