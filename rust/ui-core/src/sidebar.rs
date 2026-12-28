use super::*;
use chat_ui_media::preferences::folder_file;
use serde::Serialize;
use std::{
    collections::{BTreeSet, HashMap},
    time::Duration,
};
use tokio::sync::oneshot;

#[derive(Clone, Debug, Default, PartialEq)]
enum Target {
    Room(i64),
    Folder(i64),
    Contact(i64),
    Message(i64, i64),
    AllRooms,
    #[default]
    More,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SidebarRow {
    pub key: String,
    #[serde(serialize_with = "model::serialize_id")]
    pub id: i64,
    pub title: String,
    pub preview: String,
    pub time: String,
    pub initial: String,
    pub avatar_index: usize,
    pub peer_online: bool,
    pub channel: bool,
    pub unread: i64,
    pub unread_label: String,
    pub selected: bool,
    #[serde(skip)]
    target: Target,
}

impl SidebarRow {
    fn room(room: &Room) -> Self {
        Self {
            key: format!("r{}", room.id),
            id: room.id,
            title: room.title.clone(),
            preview: room.preview.clone(),
            time: room.time.clone(),
            initial: room.initial.clone(),
            avatar_index: room.avatar_index,
            peer_online: room.peer_online,
            channel: room.channel,
            unread: room.unread,
            unread_label: room.unread_label.clone(),
            target: Target::Room(room.id),
            selected: false,
        }
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Waiting(Instant),
    Loading(oneshot::Receiver<Result<Value, String>>),
    Failed(String),
}

#[derive(Default)]
struct Search {
    query: String,
    scope: Option<i64>,
    hits: Vec<SidebarRow>,
    before: Option<i64>,
    phase: Phase,
    selected: Option<String>,
}

#[derive(Default)]
struct Contact {
    id: i64,
    title: String,
    username: String,
    nickname: String,
}

#[derive(Default)]
pub(super) struct Sidebar {
    mute_expiry: Option<i64>,
    contacts: Vec<Contact>,
    collapsed: BTreeSet<i64>,
    search: Search,
}

impl Sidebar {
    pub(super) fn contact_title(&self, user: i64) -> Option<&str> {
        self.contacts
            .iter()
            .find(|c| c.id == user)
            .map(|c| c.title.as_str())
    }
}

impl State {
    pub fn drop_folder(&self, key: &str) -> Option<i64> {
        match self.sidebar.iter().find(|row| row.key == key)?.target {
            Target::Folder(id) => Some(id),
            Target::Room(id) => self
                .rooms
                .iter()
                .find(|room| room.id == id)
                .map(|room| room.folder),
            _ => None,
        }
    }
}
impl Chat {
    pub(super) fn search_scope(&self) -> Option<i64> {
        self.sidebar.search.scope
    }
    pub(super) fn restore_folders(&mut self) {
        self.sidebar.collapsed =
            chat_ui_media::preferences::load(&folder_file(&self.state.server, self.state.user))
                .unwrap_or_default();
    }

    pub(super) fn filter_rooms(&mut self, query: String, scope: Option<i64>) {
        self.room_filter = chat_client::RoomFilter::new(&query);
        for room in &mut self.state.rooms {
            room.filter(&self.room_filter);
        }
        let phase = if self.state.online && !self.room_filter.is_empty() {
            Phase::Waiting(Instant::now() + Duration::from_millis(250))
        } else {
            Phase::Idle
        };
        self.sidebar.search = Search {
            query,
            scope,
            phase,
            ..Search::default()
        };
        self.refresh_sidebar();
    }

    pub(super) fn invalidate_search(&mut self) {
        let search = &self.sidebar.search;
        if !search.query.is_empty() || search.scope.is_some() {
            self.filter_rooms(search.query.clone(), search.scope);
        }
    }

    pub(super) fn search_changed(&mut self, room: i64, message: Option<i64>) {
        let search = &self.sidebar.search;
        if search.scope.is_some_and(|scope| scope != room) {
            return;
        }
        let affected = |row: &SidebarRow| {
            matches!(row.target, Target::Message(id, mid)
                if id == room && message.is_none_or(|m| m == mid))
        };
        if matches!(search.phase, Phase::Loading(_)) || search.hits.iter().any(affected) {
            self.invalidate_search();
        }
    }

    pub(super) fn search_room_removed(&mut self, room: i64) {
        if self.search_scope() == Some(room) {
            self.filter_rooms(self.sidebar.search.query.clone(), None);
        } else {
            self.search_changed(room, None);
        }
    }

    pub(super) fn update_contacts(&mut self, page: &Value) {
        self.sidebar.contacts = page["users"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some(Contact {
                    id: v["id"].as_i64()?,
                    title: model::name(v).into(),
                    username: v["username"].as_str().unwrap_or_default().into(),
                    nickname: v["nickname"].as_str().unwrap_or_default().into(),
                })
            })
            .collect();
        self.refresh_sidebar();
        if self.state.pin.is_some() {
            self.sync_room();
        }
    }
    pub(super) fn refresh_sidebar(&mut self) {
        let rows = &mut self.state.sidebar;
        rows.clear();
        let search = &self.sidebar.search;
        if let Some(scope) = search.scope {
            let title = self
                .state
                .rooms
                .iter()
                .find(|r| r.id == scope)
                .map_or("当前会话", |r| &r.title);
            rows.push(SidebarRow {
                key: "scope".into(),
                title: format!("在「{title}」中搜索"),
                preview: "切换到全部会话".into(),
                initial: "×".into(),
                target: Target::AllRooms,
                ..Default::default()
            });
        } else if !self.room_filter.is_empty() || self.folders.is_empty() {
            rows.extend(
                self.state
                    .rooms
                    .iter()
                    .filter(|r| !r.filtered_out)
                    .map(SidebarRow::room),
            );
        } else {
            let mut groups = HashMap::<i64, Vec<&Room>>::new();
            let now = chrono::Utc::now().timestamp_millis();
            self.sidebar.mute_expiry = None;
            for room in self.state.rooms.iter().filter(|r| !r.hidden) {
                if room.notification_level == 2 && room.mute_until > now {
                    self.sidebar.mute_expiry = Some(
                        self.sidebar
                            .mute_expiry
                            .map_or(room.mute_until, |at| at.min(room.mute_until)),
                    );
                }
                groups.entry(room.folder).or_default().push(room);
            }
            for (id, name) in self
                .folders
                .iter()
                .map(|(id, name)| (*id, name.as_str()))
                .chain([(0, "未分组")])
            {
                let members = groups.remove(&id).unwrap_or_default();
                let collapsed = self.sidebar.collapsed.contains(&id);
                let unread = members
                    .iter()
                    .filter(|r| {
                        r.notification_level != 2 || (r.mute_until != 0 && r.mute_until <= now)
                    })
                    .map(|r| r.unread.max(0))
                    .fold(0i64, i64::saturating_add);
                rows.push(SidebarRow {
                    key: format!("f{id}"),
                    title: name.into(),
                    preview: format!("{} 个会话", members.len()),
                    initial: if collapsed { "▸" } else { "▾" }.into(),
                    unread,
                    unread_label: chat_theme::conversation::unread_label(unread, false),
                    target: Target::Folder(id),
                    ..Default::default()
                });
                if !collapsed {
                    rows.extend(members.into_iter().map(SidebarRow::room));
                }
            }
        }
        if search.scope.is_none() && !self.room_filter.is_empty() {
            let visible: BTreeSet<_> = self
                .state
                .rooms
                .iter()
                .filter(|r| !r.filtered_out)
                .filter_map(|r| match r.readers {
                    Readers::Direct(peer) => Some(peer),
                    _ => None,
                })
                .collect();
            for c in &self.sidebar.contacts {
                if visible.contains(&c.id)
                    || !self
                        .room_filter
                        .matches(&[&c.username, &c.nickname, &c.title])
                {
                    continue;
                }
                rows.push(SidebarRow {
                    key: format!("c{}", c.id),
                    title: c.title.clone(),
                    initial: chat_theme::initial(&c.title),
                    avatar_index: chat_theme::avatar_index(&c.title, None),
                    preview: format!("好友 · {}", c.username),
                    peer_online: self.presence.is_online(c.id),
                    target: Target::Contact(c.id),
                    ..Default::default()
                });
            }
        }
        rows.extend_from_slice(&search.hits);
        let more = match &search.phase {
            Phase::Failed(reason) => Some(("重试搜索", reason.as_str())),
            Phase::Idle if search.before.is_some() => Some(("加载更多", "聊天记录")),
            _ => None,
        };
        if let Some((title, preview)) = more {
            rows.push(SidebarRow {
                key: "more".into(),
                title: title.into(),
                preview: preview.into(),
                initial: "…".into(),
                ..Default::default()
            });
        }
        for row in rows {
            row.selected = search.selected.as_ref() == Some(&row.key);
        }
    }

    fn request_search(&mut self) {
        let search = &self.sidebar.search;
        if !self.state.online
            || search.query.trim().is_empty()
            || matches!(search.phase, Phase::Loading(_))
        {
            return;
        }
        let mut params = json!({"query":search.query.trim()});
        if let Some(id) = search.scope {
            params["conversation"] = id.into();
        }
        if let Some(id) = search.before {
            params["before"] = id.into();
        }
        let (tx, rx) = oneshot::channel();
        self.sidebar.search.phase =
            if self.submit(Command::Request("search_all_messages", params, tx)) {
                Phase::Loading(rx)
            } else {
                Phase::Failed(self.state.notice.clone())
            };
        self.refresh_sidebar();
    }

    pub(super) fn poll_search(&mut self, now: Instant) -> bool {
        use oneshot::error::TryRecvError;
        if self
            .sidebar
            .mute_expiry
            .is_some_and(|at| at <= chrono::Utc::now().timestamp_millis())
        {
            self.sidebar.mute_expiry = None;
            self.refresh_sidebar();
            return true;
        }
        let search = &mut self.sidebar.search;
        let result = match &mut search.phase {
            Phase::Waiting(at) if now >= *at => {
                self.request_search();
                return true;
            }
            Phase::Loading(rx) => match rx.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Closed) => Err("搜索中断".into()),
            },
            _ => return false,
        };
        match result {
            Ok(page) => {
                search.before = page["next_before"].as_i64().filter(|id| *id > 0);
                for hit in page["messages"].as_array().into_iter().flatten() {
                    let (Some(id), Some(mid)) = (hit["conversation"].as_i64(), hit["id"].as_i64())
                    else {
                        continue;
                    };
                    let title = hit["title"].as_str().unwrap_or("聊天记录");
                    search.hits.push(SidebarRow {
                        key: format!("m{mid}"),
                        title: title.into(),
                        initial: "搜".into(),
                        time: chat_theme::conversation::timestamp(
                            hit["timestamp"].as_i64().unwrap_or_default(),
                        ),
                        preview: chat_client::preview_prefix(
                            hit["snippet"].as_str().unwrap_or(""),
                            100,
                        )
                        .replace(['\r', '\n'], " "),
                        target: Target::Message(id, mid),
                        ..Default::default()
                    });
                }
                search.phase = Phase::Idle;
            }
            Err(e) => search.phase = Phase::Failed(e),
        }
        self.refresh_sidebar();
        true
    }

    pub(super) fn sidebar_action(&mut self, key: &str) -> bool {
        let target = self
            .state
            .sidebar
            .iter()
            .find(|r| r.key == key)
            .map(|r| r.target.clone());
        match target {
            Some(Target::Contact(id)) => {
                return self.call("open_direct_conversation", json!({"user":id}));
            }
            Some(Target::Room(id)) => return self.select_room(id),
            Some(Target::Message(id, message)) => {
                self.sidebar.search.selected = Some(key.into());
                self.refresh_sidebar();
                return self.locate(id, message);
            }
            Some(Target::Folder(id)) => {
                let closed = &mut self.sidebar.collapsed;
                if !closed.remove(&id) {
                    closed.insert(id);
                }
                if chat_ui_media::preferences::save(
                    &folder_file(&self.state.server, self.state.user),
                    &self.sidebar.collapsed,
                )
                .is_err()
                {
                    self.state.notice = "无法保存分组折叠状态".into();
                }
                self.refresh_sidebar();
            }
            Some(Target::More) => self.request_search(),
            Some(Target::AllRooms) => self.filter_rooms(self.sidebar.search.query.clone(), None),
            None => return false,
        }
        true
    }

    pub(super) fn sidebar_key(&mut self, key: &str) -> bool {
        let search = &mut self.sidebar.search;
        if key == "scope" {
            let scope = (self.state.active > 0).then_some(self.state.active);
            self.filter_rooms(String::new(), scope);
            return true;
        }
        if key == "all" {
            let query = search.query.clone();
            self.filter_rooms(query, None);
            return true;
        }
        if self.room_filter.is_empty() {
            return false;
        }
        let rows = &self.state.sidebar;
        let current = rows
            .iter()
            .position(|row| Some(&row.key) == search.selected.as_ref());
        let hits_only = matches!(key, "next" | "previous");
        let eligible = |row: &&SidebarRow| match row.target {
            Target::Message(..) => true,
            Target::Room(_) | Target::Contact(_) => !hits_only,
            Target::More => key == "enter",
            _ => false,
        };
        let next = match key {
            "enter" => current
                .map(|i| &rows[i])
                .or_else(|| rows.iter().find(eligible)),
            "previous" | "up" => rows[..current.unwrap_or(0)].iter().rev().find(eligible),
            "next" | "down" => rows[current.map_or(0, |i| i + 1)..].iter().find(eligible),
            _ => return false,
        };
        let Some(row) = next else {
            if matches!(key, "next" | "down")
                && search.before.is_some()
                && !matches!(search.phase, Phase::Loading(_))
            {
                self.request_search();
                return true;
            }
            return false;
        };
        let target = row.key.clone();
        if hits_only || key == "enter" {
            return self.sidebar_action(&target);
        }
        search.selected = Some(target);
        self.refresh_sidebar();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_counts_skip_hidden_and_muted_rooms_and_contacts_are_unique() {
        let mut c = Chat::default();
        c.state.user = 1;
        c.folders.push((7, "常用".into()));
        c.state.rooms=[
            json!({"id":10,"kind":"direct","user":2,"username":"Bob","folder":7,"unread":2}),
            json!({"id":11,"kind":"group","folder":7,"hidden":true,"unread":8}),
            json!({"id":12,"kind":"group","folder":7,"notification_level":2,"unread":9}),
            json!({"id":13,"kind":"group","folder":7,"notification_level":2,"mute_until":1,"unread":3}),
        ].iter().filter_map(Room::parse).collect();
        c.update_contacts(
            &json!({"users":[{"id":2,"username":"Bob"},{"id":3,"nickname":"Bobby"}]}),
        );
        assert_eq!(c.state.sidebar[0].unread, 5);
        assert_eq!(c.state.drop_folder("r10"), Some(7));
        assert_eq!(c.state.drop_folder("r11"), None);
        assert_eq!(c.state.drop_folder("f0"), Some(0));
        c.filter_rooms("bob".into(), None);
        assert_eq!(
            c.state
                .sidebar
                .iter()
                .map(|r| r.key.as_str())
                .collect::<Vec<_>>(),
            ["r10", "c3"]
        );
        assert_eq!(c.state.drop_folder("c3"), None);
    }
    #[test]
    fn collapsed_folders_reopen_for_filtering_and_keep_the_mention_badge() {
        let mut chat = Chat::default();
        chat.state.user = 1;
        chat.state.rooms.push(Room::parse(&json!({"id":23,"kind":"group","folder":3,"username":"team","unread":4,"unread_mention":true})).unwrap());
        chat.folders.push((3, "团队".into()));
        chat.sidebar.collapsed.insert(3);
        chat.refresh_sidebar();
        assert!(!chat.state.sidebar.iter().any(|r| r.id == 23));
        chat.dispatch(Action::FilterRooms {
            query: "team".into(),
        });
        assert_eq!(chat.state.sidebar[0].unread_label, "@ 4");
        chat.dispatch(Action::FilterRooms {
            query: String::new(),
        });
        assert!(!chat.state.sidebar.iter().any(|r| r.id == 23));
    }

    #[test]
    fn delayed_search_cannot_replace_the_next_result_or_survive_a_clear() {
        let mut c = Chat::default();
        c.state.user = 1;
        c.state.online = true;
        c.filter_rooms("old".into(), None);
        let (old, rx) = oneshot::channel();
        c.sidebar.search.phase = Phase::Loading(rx);
        c.filter_rooms("new".into(), None);
        assert!(
            old.send(Ok(json!({"messages":[{"id":8,"conversation":2}]})))
                .is_err()
        );
        let (current, rx) = oneshot::channel();
        c.sidebar.search.phase = Phase::Loading(rx);
        current
            .send(Ok(
                json!({"messages":[{"id":9,"conversation":2,"snippet":"new"}],"next_before":9}),
            ))
            .unwrap();
        assert!(c.poll_search(Instant::now()));
        assert_eq!(c.state.sidebar[0].preview, "new");
        assert_eq!(c.state.sidebar[1].title, "加载更多");
        c.event(Event::Notification(
            "message_updated".into(),
            json!({"conversation":3,"id":8,"deleted":true}),
        ));
        assert_eq!(c.state.sidebar[0].preview, "new");
        c.event(Event::Notification(
            "conversation_view".into(),
            json!({"conversation":2,"action":"clear"}),
        ));
        assert!(c.state.sidebar.is_empty());
    }
}
