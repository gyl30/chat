//! 会话列表的本地副本，只向服务端索取变化。
use super::*;
use crate::{
    conversations::{self, ListChange, ListUpdate, int},
    store::Replica,
};
use tokio::time::Instant;

/// 本机算出的变化不必立即同步，但游标需要跟上。
const LAG: Duration = Duration::from_secs(30);
const REFRESHED: usize = 20;

#[derive(Default)]
pub(super) struct List {
    replica: Replica,
    rooms: Vec<Value>,
}

/// 等待同步回复期间，本机先行处理的消息和已读。
#[derive(Default)]
struct Live {
    read: i64,
    arrived: Vec<(i64, bool)>,
}

#[derive(Default)]
pub(super) struct Progress {
    running: bool,
    again: bool,
    /// 从零开始同步，完成后的列表是完整的。
    whole: bool,
    live: HashMap<i64, Live>,
    due: Option<Instant>,
    /// 本次连接首轮同步中变化的会话，首轮完成后为空。
    changed: Option<HashSet<i64>>,
    finished: bool,
}

fn clock() -> i64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_millis() as i64
}

/// 界面用本机时间判断禁言是否到期。
fn shown(entry: &Value, clock: i64) -> Value {
    let mut entry = entry.clone();
    if let Some(until) = entry["speech_until"].as_i64().filter(|&t| t > 0) {
        entry["speech_until"] = until.saturating_add(clock).into();
    }
    entry
}

/// 回复可能早于已经显示的消息和已读，保留较新的部分。
fn reconcile(entry: &mut Value, current: &Value, live: Option<&Live>) {
    let last = int(&entry["last"]["id"]);
    if let Some(live) = live {
        if live.read >= last && live.read > 0 {
            entry["unread"] = 0.into();
            entry["unread_mention"] = false.into();
        }
        for &(id, mentioned) in &live.arrived {
            if id > last && id > live.read {
                entry["unread"] = (int(&entry["unread"]) + 1).into();
                if mentioned {
                    entry["unread_mention"] = true.into();
                }
            }
        }
    }
    let known = int(&entry["revision"]).max(int(&entry["last"]["revision"]));
    if int(&current["last"]["revision"]) > known {
        for key in ["last", "activity", "hidden"] {
            entry[key] = current[key].clone();
        }
    }
}

/// 改名后更新摘要和置顶消息的发送者，返回是否有变化。
fn rename(room: &mut Value, people: &[Value]) -> bool {
    let mut changed = false;
    for part in ["last", "pinned_message"] {
        if let Some(person) = people
            .iter()
            .find(|p| p["id"].is_number() && p["id"] == room[part]["from"])
        {
            for key in ["username", "nickname", "avatar_revision", "has_avatar"] {
                room[part][key] = person[key].clone();
            }
            changed = true;
        }
    }
    changed
}

impl Session<'_> {
    /// 读取本地副本，返回是否曾经同步过。
    pub(super) fn load_list(&mut self) -> Result<bool> {
        let (replica, mut rooms) = self.store.replica()?;
        if replica.revision == 0 {
            self.list = List::default();
            return Ok(false);
        }
        conversations::sort(&mut rooms);
        self.list = List { replica, rooms };
        Ok(true)
    }

    fn update(&self) -> ListUpdate {
        ListUpdate {
            folders: self
                .list
                .replica
                .folders
                .as_array()
                .cloned()
                .unwrap_or_default(),
            ..ListUpdate::default()
        }
    }

    pub(super) fn whole_list(&self, settled: bool) -> Event {
        let clock = self.list.replica.clock;
        Event::Conversations(ListUpdate {
            replace: true,
            conversations: self.list.rooms.iter().map(|r| shown(r, clock)).collect(),
            settled,
            ..self.update()
        })
    }

    pub(super) async fn sync(&mut self, wire: &mut Wire) -> Result<()> {
        if self.link.sync.running {
            self.link.sync.again = true;
            return Ok(());
        }
        self.request_changes(wire).await?;
        self.emit(Event::Syncing).await
    }

    pub(super) async fn sync_if_due(&mut self, wire: &mut Wire) -> Result<()> {
        if self.link.sync.due.is_some_and(|due| due <= Instant::now()) {
            self.sync(wire).await?;
        }
        Ok(())
    }

    async fn request_changes(&mut self, wire: &mut Wire) -> Result<()> {
        let since = self.list.replica.revision;
        let progress = &mut self.link.sync;
        progress.running = true;
        progress.whole |= since == 0;
        progress.live.clear();
        progress.due = None;
        self.start(wire, "sync", &json!({"since":since}), Waiting::Sync)
            .await
    }

    fn drop_replica(&mut self) -> Result<()> {
        self.store.drop_replica()?;
        self.list = List::default();
        self.link.fresh.clear();
        self.link.refreshes.clear();
        Ok(())
    }

    pub(super) async fn synced(&mut self, wire: &mut Wire, result: Result<Value>) -> Result<()> {
        self.link.sync.running = false;
        let mut reply = match result {
            Ok(reply) => reply,
            Err(Error::Rejected(reason)) => {
                self.link.sync.again = false;
                self.emit(Event::Conversations(ListUpdate {
                    settled: true,
                    ..self.update()
                }))
                .await?;
                return self.emit(Event::Error(reason)).await;
            }
            Err(e) => return Err(e),
        };
        let epoch = reply["epoch"].as_str().unwrap_or_default().to_owned();
        if self.list.replica.revision > 0 && epoch != self.list.replica.epoch {
            self.drop_replica()?;
            return self.request_changes(wire).await;
        }
        if reply["reset"] == true {
            self.drop_replica()?;
            self.link.sync.whole = true;
        }
        let ids = |v: &Value| -> Vec<i64> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .collect()
        };
        let array = |v: &mut Value| match v.take() {
            Value::Array(items) => items,
            _ => Vec::new(),
        };
        let since = self.list.replica.revision;
        let removed = ids(&reply["removed"]);
        let people = array(&mut reply["people"]);
        let mut entries = array(&mut reply["conversations"]);
        entries.retain(|entry| entry["id"].is_i64());
        let changed: HashSet<i64> = entries.iter().map(|entry| int(&entry["id"])).collect();
        let mut previous: HashMap<i64, Value> = HashMap::new();
        let mut renamed = Vec::new();
        self.list.rooms.retain_mut(|room| {
            let id = int(&room["id"]);
            if changed.contains(&id) {
                previous.insert(id, room.take());
                return false;
            }
            if removed.contains(&id) {
                return false;
            }
            if rename(room, &people) {
                renamed.push(room.clone());
            }
            true
        });
        for entry in &mut entries {
            let id = int(&entry["id"]);
            reconcile(
                entry,
                previous.get(&id).unwrap_or(&Value::Null),
                self.link.sync.live.get(&id),
            );
        }
        self.list.rooms.extend(entries.iter().cloned());
        conversations::sort(&mut self.list.rooms);
        entries.append(&mut renamed);
        self.list.replica = Replica {
            epoch,
            revision: int(&reply["revision"]),
            clock: reply["server_time"]
                .as_i64()
                .map_or(self.list.replica.clock, |server| clock() - server),
            folders: reply["folders"].take(),
        };
        self.store
            .save_sync(since, &self.list.replica, &entries, &removed, &people)?;
        let more = reply["more"] == true;
        if !self.link.sync.finished {
            self.link
                .sync
                .changed
                .get_or_insert_default()
                .extend(changed);
        }
        let again = !more && std::mem::take(&mut self.link.sync.again);
        let settled = !more && !again;
        if !more && std::mem::take(&mut self.link.sync.whole) {
            self.emit(self.whole_list(settled)).await?;
        } else {
            let clock = self.list.replica.clock;
            self.emit(Event::Conversations(ListUpdate {
                conversations: entries.iter().map(|entry| shown(entry, clock)).collect(),
                removed,
                settled,
                ..self.update()
            }))
            .await?;
        }
        if more || again {
            self.request_changes(wire).await?;
        }
        if !more && !std::mem::replace(&mut self.link.sync.finished, true) {
            self.first_synced(wire).await?;
        }
        Ok(())
    }

    async fn first_synced(&mut self, wire: &mut Wire) -> Result<()> {
        if self.store.has_muted()? {
            // 完整的会话列表才能证明用户在离线期间已经退群。
            let rooms: Vec<_> = self
                .list
                .rooms
                .iter()
                .map(|room| int(&room["id"]))
                .collect();
            if self.store.reconcile_muted(&rooms)? {
                self.outbox().await?;
            }
        }
        let changed = self.link.sync.changed.take().unwrap_or_default();
        let mut recent: Vec<_> = self
            .list
            .rooms
            .iter()
            .map(|room| (int(&room["activity"]), int(&room["id"])))
            .collect();
        recent.sort_unstable_by(|a, b| b.cmp(a));
        recent.truncate(REFRESHED);
        self.link.refreshes.extend(
            recent
                .into_iter()
                .map(|(_, id)| id)
                .filter(|id| changed.contains(id)),
        );
        self.refresh_next(wire).await
    }

    /// 本机算出的一个会话的新状态。
    async fn changed(&mut self, index: usize) -> Result<()> {
        self.link
            .sync
            .due
            .get_or_insert_with(|| Instant::now() + LAG);
        let entry = shown(&self.list.rooms[index], self.list.replica.clock);
        self.emit(Event::Conversation(entry)).await
    }

    pub(super) async fn received(&mut self, wire: &mut Wire, message: &Value) -> Result<()> {
        let change = conversations::receive_message(&mut self.list.rooms, message, self.user);
        let entry = match change {
            ListChange::Changed(index) => Some(&self.list.rooms[index]),
            _ => None,
        };
        self.store.save_message(message, entry)?;
        self.overtake_first(int(&message["conversation"]));
        match change {
            ListChange::Changed(index) => {
                if self.link.sync.running && message["from"] != self.user {
                    self.link
                        .sync
                        .live
                        .entry(int(&message["conversation"]))
                        .or_default()
                        .arrived
                        .push((
                            int(&message["id"]),
                            conversations::mentions(message, self.user),
                        ));
                }
                self.changed(index).await
            }
            ListChange::Unknown => self.sync(wire).await,
            ListChange::Unchanged => Ok(()),
        }
    }

    pub(super) async fn updated(&mut self, wire: &mut Wire, message: &Value) -> Result<()> {
        self.store.save_message(message, None)?;
        self.overtake_first(int(&message["conversation"]));
        if conversations::shows(&self.list.rooms, message) {
            self.sync(wire).await?;
        }
        Ok(())
    }

    pub(super) async fn read(
        &mut self,
        wire: &mut Wire,
        conversation: &Value,
        message: &Value,
    ) -> Result<()> {
        let (Some(room), Some(message)) = (conversation.as_i64(), message.as_i64()) else {
            return self.sync(wire).await;
        };
        if self.link.sync.running {
            let live = self.link.sync.live.entry(room).or_default();
            live.read = live.read.max(message);
        }
        match conversations::mark_read(&mut self.list.rooms, room, message) {
            ListChange::Changed(index) => {
                self.store.save_entry(&self.list.rooms[index])?;
                self.changed(index).await
            }
            ListChange::Unknown => self.sync(wire).await,
            ListChange::Unchanged => Ok(()),
        }
    }

    pub(super) fn leave(&mut self, room: i64) -> Result<()> {
        self.list.rooms.retain(|entry| entry["id"] != room);
        self.link.fresh.remove(&room);
        let replica = &self.list.replica;
        self.store
            .save_sync(replica.revision, replica, &[], &[room], &[])?;
        Ok(())
    }
}
