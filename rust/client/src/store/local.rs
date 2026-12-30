//! 会话列表和消息的本地副本。游标只与它对应的数据在同一事务中前移。
use super::Store;
use crate::merge;
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde_json::{Value, json};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS replicas (
        user INTEGER PRIMARY KEY, epoch TEXT NOT NULL, revision INTEGER NOT NULL,
        clock INTEGER NOT NULL, folders TEXT
    );
    CREATE TABLE IF NOT EXISTS conversations (
        user INTEGER NOT NULL, id INTEGER NOT NULL, payload TEXT NOT NULL, PRIMARY KEY(user,id)
    );
    CREATE TABLE IF NOT EXISTS histories (
        user INTEGER NOT NULL, conversation INTEGER NOT NULL, revision INTEGER NOT NULL,
        oldest INTEGER NOT NULL, complete INTEGER NOT NULL, visible_after INTEGER NOT NULL,
        positions TEXT, PRIMARY KEY(user,conversation)
    );
    CREATE TABLE IF NOT EXISTS messages (
        user INTEGER NOT NULL, conversation INTEGER NOT NULL, id INTEGER NOT NULL,
        revision INTEGER NOT NULL, quoted INTEGER, payload TEXT NOT NULL,
        PRIMARY KEY(user,conversation,id)
    );
    CREATE INDEX IF NOT EXISTS messages_quoted ON messages(user,conversation,quoted)
        WHERE quoted IS NOT NULL;";

#[derive(Default)]
pub struct Replica {
    pub epoch: String,
    pub revision: i64,
    /// 本机时间减去服务器时间，毫秒。
    pub clock: i64,
    pub folders: Value,
}

/// 本地保存着会话中从 `oldest` 起的全部消息，`complete` 表示更早已没有消息。
#[derive(Clone, Default)]
pub struct History {
    pub revision: i64,
    oldest: i64,
    complete: bool,
    visible_after: i64,
    positions: Value,
}

impl History {
    /// `message` 之前的消息是否接得上本地保存的范围。
    pub fn reaches(&self, message: i64) -> bool {
        self.revision > 0 && message >= self.oldest
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Window {
    Latest,
    Around(i64),
    Before(i64),
    After(i64),
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or_default()
}

fn rows(page: &Value) -> &[Value] {
    page["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

struct Room<'a> {
    db: &'a Connection,
    user: i64,
    id: i64,
}

impl Room<'_> {
    fn history(&self) -> Result<History> {
        self.db
            .prepare_cached(
                "SELECT revision,oldest,complete,visible_after,positions FROM histories
                 WHERE user=?1 AND conversation=?2",
            )?
            .query_row([self.user, self.id], |r| {
                Ok(History {
                    revision: r.get(0)?,
                    oldest: r.get(1)?,
                    complete: r.get(2)?,
                    visible_after: r.get(3)?,
                    positions: r.get(4)?,
                })
            })
            .optional()
            .map(Option::unwrap_or_default)
    }

    fn save(&self, h: &History) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT OR REPLACE INTO histories(user,conversation,revision,oldest,complete,visible_after,positions)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)",
            )?
            .execute(params![
                self.user,
                self.id,
                h.revision,
                h.oldest,
                h.complete,
                h.visible_after,
                h.positions
            ])?;
        Ok(())
    }

    fn message(&self, id: i64) -> Result<Option<Value>> {
        self.db
            .prepare_cached(
                "SELECT payload FROM messages WHERE user=?1 AND conversation=?2 AND id=?3",
            )?
            .query_row([self.user, self.id, id], |r| r.get(0))
            .optional()
    }

    fn write(&self, message: &Value) -> Result<()> {
        self.db
            .prepare_cached(
                "INSERT INTO messages(user,conversation,id,revision,quoted,payload)
                 VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(user,conversation,id)
                 DO UPDATE SET revision=excluded.revision,quoted=excluded.quoted,payload=excluded.payload",
            )?
            .execute(params![
                self.user,
                self.id,
                int(&message["id"]),
                int(&message["revision"]),
                message["reply"]["id"].as_i64(),
                message
            ])?;
        Ok(())
    }

    fn put(&self, message: &Value) -> Result<()> {
        let mut message = message.clone();
        if let Some(stored) = self.message(int(&message["id"]))? {
            if int(&stored["revision"]) > int(&message["revision"]) {
                return Ok(());
            }
            merge::reactions(&mut message, &stored);
            merge::summary(&mut message, &stored["poll"]);
        }
        if let Some(quoted) = message["reply"]["id"].as_i64()
            && let Some(source) = self.message(quoted)?
        {
            merge::quote(&mut message["reply"], &source);
        }
        self.write(&message)
    }

    /// 引用随被引用的消息变化，引用者自己的版本不变。
    fn patch_quotes(&self, source: &Value) -> Result<()> {
        if source["deleted"] != true && source["edited_at"].is_null() {
            return Ok(());
        }
        let quoting = self
            .db
            .prepare_cached(
                "SELECT payload FROM messages WHERE user=?1 AND conversation=?2 AND quoted=?3",
            )?
            .query_map([self.user, self.id, int(&source["id"])], |r| r.get(0))?
            .collect::<Result<Vec<Value>>>()?;
        for mut row in quoting {
            merge::quote(&mut row["reply"], source);
            self.write(&row)?;
        }
        Ok(())
    }

    fn trim(&self, history: &mut History) -> Result<()> {
        if history.visible_after >= history.oldest {
            history.complete = true;
        }
        self.db
            .prepare_cached(
                "DELETE FROM messages WHERE user=?1 AND conversation=?2 AND (id<?3 OR id<=?4)",
            )?
            .execute([self.user, self.id, history.oldest, history.visible_after])?;
        // 引用者还在，但被引用的内容已经清除。
        self.db
            .prepare_cached(
                "UPDATE messages SET quoted=NULL,payload=json_set(payload,'$.reply',NULL)
                 WHERE user=?1 AND conversation=?2 AND quoted<=?3",
            )?
            .execute([self.user, self.id, history.visible_after])?;
        Ok(())
    }

    fn older(&self, history: &History, below: i64, limit: usize) -> Result<(Vec<Value>, bool)> {
        let mut found = self
            .db
            .prepare_cached(
                "SELECT payload FROM messages WHERE user=?1 AND conversation=?2 AND id<?3
                 ORDER BY id DESC LIMIT ?4",
            )?
            .query_map(params![self.user, self.id, below, limit as i64 + 1], |r| {
                r.get(0)
            })?
            .collect::<Result<Vec<Value>>>()?;
        let more = found.len() > limit || !history.complete;
        found.truncate(limit);
        found.reverse();
        Ok((found, more))
    }

    fn newer(&self, from: i64, limit: usize) -> Result<(Vec<Value>, bool)> {
        let mut found = self
            .db
            .prepare_cached(
                "SELECT payload FROM messages WHERE user=?1 AND conversation=?2 AND id>=?3
                 ORDER BY id LIMIT ?4",
            )?
            .query_map(params![self.user, self.id, from, limit as i64 + 1], |r| {
                r.get(0)
            })?
            .collect::<Result<Vec<Value>>>()?;
        let more = found.len() > limit;
        found.truncate(limit);
        Ok((found, more))
    }

    fn forget(&self) -> Result<()> {
        for table in ["messages", "histories"] {
            self.db.execute(
                &format!("DELETE FROM {table} WHERE user=?1 AND conversation=?2"),
                [self.user, self.id],
            )?;
        }
        Ok(())
    }
}

pub(super) fn wipe(db: &Connection, user: i64) -> Result<()> {
    for table in ["replicas", "conversations", "histories", "messages"] {
        db.execute(&format!("DELETE FROM {table} WHERE user=?1"), [user])?;
    }
    Ok(())
}

fn write_entry(db: &Connection, user: i64, entry: &Value) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO conversations(user,id,payload) VALUES(?1,?2,?3)
         ON CONFLICT(user,id) DO UPDATE SET payload=excluded.payload",
    )?
    .execute(params![user, int(&entry["id"]), entry])?;
    Ok(())
}

/// 名称和头像保存在每条消息和引用里，用户改名后一并更新。
fn rename(db: &Connection, user: i64, person: &Value) -> Result<()> {
    db.execute(
        "UPDATE messages SET payload=json_set(payload,'$.username',?2->>'username','$.nickname',?2->>'nickname',
            '$.avatar_revision',?2->>'avatar_revision','$.has_avatar',json(?2->'has_avatar'))
         WHERE user=?1 AND payload->>'from'=?2->>'id'",
        params![user, person],
    )?;
    db.execute(
        "UPDATE messages SET payload=json_set(payload,'$.reply.username',?2->>'username','$.reply.nickname',?2->>'nickname')
         WHERE user=?1 AND quoted IS NOT NULL AND payload->>'$.reply.from'=?2->>'id'",
        params![user, person],
    )?;
    db.execute(
        "UPDATE messages SET payload=json_set(payload,'$.forwarded_from',coalesce(nullif(?2->>'nickname',''),?2->>'username'))
         WHERE user=?1 AND payload->>'forwarded_user'=?2->>'id'",
        params![user, person],
    )?;
    Ok(())
}

impl Store {
    /// 副本丢失最近的写入时可以重新同步，不必每次等待落盘；其余数据仍然等待。
    fn copying<T>(&mut self, write: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.db.pragma_update(None, "synchronous", "normal")?;
        let result = self.db.transaction().and_then(|tx| {
            let value = write(&tx)?;
            tx.commit()?;
            Ok(value)
        });
        self.db.pragma_update(None, "synchronous", "full")?;
        result
    }

    fn room(&self, id: i64) -> Room<'_> {
        Room {
            db: &self.db,
            user: self.user,
            id,
        }
    }

    pub fn replica(&self) -> Result<(Replica, Vec<Value>)> {
        let replica = self
            .db
            .query_row(
                "SELECT epoch,revision,clock,folders FROM replicas WHERE user=?1",
                [self.user],
                |r| {
                    Ok(Replica {
                        epoch: r.get(0)?,
                        revision: r.get(1)?,
                        clock: r.get(2)?,
                        folders: r.get(3)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default();
        let rooms = self
            .db
            .prepare("SELECT payload FROM conversations WHERE user=?1")?
            .query_map([self.user], |r| r.get(0))?
            .collect::<Result<_>>()?;
        Ok((replica, rooms))
    }

    /// 从 `since` 起一次同步的结果。`entries` 已与本机更新的内容合并。
    /// 副本已被另一个窗口退出登录时清除的，不能只留下一部分。
    pub fn save_sync(
        &mut self,
        since: i64,
        replica: &Replica,
        entries: &[Value],
        removed: &[i64],
        people: &[Value],
    ) -> Result<()> {
        let user = self.user;
        self.copying(|tx| {
            if since == 0 {
                tx.execute("DELETE FROM conversations WHERE user=?1", [user])?;
            } else if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM replicas WHERE user=?1)",
                [user],
                |r| r.get(0),
            )? {
                return Ok(());
            }
            tx.execute(
                "INSERT OR REPLACE INTO replicas(user,epoch,revision,clock,folders)
                 VALUES(?1,?2,?3,?4,?5)",
                params![
                    user,
                    replica.epoch,
                    replica.revision,
                    replica.clock,
                    replica.folders
                ],
            )?;
            for entry in entries {
                write_entry(tx, user, entry)?;
            }
            for &id in removed {
                tx.execute(
                    "DELETE FROM conversations WHERE user=?1 AND id=?2",
                    [user, id],
                )?;
                Room { db: tx, user, id }.forget()?;
            }
            for person in people {
                rename(tx, user, person)?;
            }
            Ok(())
        })
    }

    pub fn save_entry(&mut self, entry: &Value) -> Result<()> {
        let user = self.user;
        self.copying(|tx| write_entry(tx, user, entry))
    }

    pub fn drop_replica(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        wipe(&tx, self.user)?;
        tx.commit()
    }

    pub fn history(&self, conversation: i64) -> Result<History> {
        self.room(conversation).history()
    }

    /// 应用 `get_messages {since}` 的回复。本地副本在请求期间被清除时返回 false，需要重新读取。
    pub fn save_changes(&mut self, conversation: i64, since: i64, page: &Value) -> Result<bool> {
        let user = self.user;
        self.copying(|tx| {
            let room = Room {
                db: tx,
                user,
                id: conversation,
            };
            let mut history = room.history()?;
            if history.revision < since {
                return Ok(false);
            }
            let revision = int(&page["revision"]);
            // 服务端恢复了旧备份，之后的本地消息已不存在。
            if since > revision {
                room.forget()?;
                history = History::default();
            }
            history.visible_after = history.visible_after.max(int(&page["visible_after"]));
            if page["reset"] == true {
                if history.revision > revision {
                    return Ok(true);
                }
                tx.prepare_cached(
                    "DELETE FROM messages WHERE user=?1 AND conversation=?2 AND revision<=?3",
                )?
                .execute([user, conversation, revision])?;
                history.oldest = rows(page).first().map_or(0, |m| int(&m["id"]));
                history.complete = page["has_more"] != true;
            }
            let oldest = history.oldest;
            for message in rows(page) {
                if int(&message["id"]) >= oldest {
                    room.put(message)?;
                }
            }
            for message in rows(page) {
                room.patch_quotes(message)?;
            }
            room.trim(&mut history)?;
            history.revision = history.revision.max(revision);
            history.positions = page["read_positions"].clone();
            room.save(&history)?;
            Ok(true)
        })
    }

    /// 保存与本地范围相接的更早一页，返回是否已保存。
    pub fn save_older(&mut self, conversation: i64, before: i64, page: &Value) -> Result<bool> {
        let user = self.user;
        self.copying(|tx| {
            let room = Room {
                db: tx,
                user,
                id: conversation,
            };
            let mut history = room.history()?;
            if history.revision == 0 || history.complete || before != history.oldest {
                return Ok(false);
            }
            for message in rows(page) {
                room.put(message)?;
            }
            if let Some(first) = rows(page).first() {
                history.oldest = int(&first["id"]);
            }
            history.complete = page["has_more"] != true;
            history.visible_after = history.visible_after.max(int(&page["visible_after"]));
            room.trim(&mut history)?;
            room.save(&history)?;
            Ok(true)
        })
    }

    /// 保存实时到达的消息和随之变化的会话。没有游标的会话和范围之外的旧消息不保存。
    pub fn save_message(&mut self, message: &Value, entry: Option<&Value>) -> Result<()> {
        let id = int(&message["id"]);
        let user = self.user;
        self.copying(|tx| {
            if let Some(entry) = entry {
                write_entry(tx, user, entry)?;
            }
            let room = Room {
                db: tx,
                user,
                id: int(&message["conversation"]),
            };
            let history = room.history()?;
            if history.revision > 0 && message["hidden"] != true && id > history.visible_after {
                if id >= history.oldest {
                    room.put(message)?;
                }
                room.patch_quotes(message)?;
            }
            Ok(())
        })
    }

    /// 合并不含正文的回应或投票变化。
    pub fn save_activity(&mut self, conversation: i64, update: &Value) -> Result<()> {
        let user = self.user;
        self.copying(|tx| {
            let room = Room {
                db: tx,
                user,
                id: conversation,
            };
            if let Some(mut message) = room.message(int(&update["message"]))? {
                let reacted = merge::reactions(&mut message, update);
                if merge::summary(&mut message, &update["summary"]) || reacted {
                    room.write(&message)?;
                }
            }
            Ok(())
        })
    }

    pub fn clear_history(&mut self, conversation: i64, through: i64) -> Result<()> {
        let user = self.user;
        self.copying(|tx| {
            let room = Room {
                db: tx,
                user,
                id: conversation,
            };
            let mut history = room.history()?;
            if history.revision > 0 {
                history.visible_after = history.visible_after.max(through);
                room.trim(&mut history)?;
                room.save(&history)?;
            }
            Ok(())
        })
    }

    /// 从本地范围取一页，形状与服务端的回复相同。范围内没有所需消息时为空。
    pub fn page(&self, conversation: i64, window: Window) -> Result<Option<Value>> {
        let room = self.room(conversation);
        let history = room.history()?;
        if history.revision == 0 {
            return Ok(None);
        }
        let (messages, has_more, has_newer) = match window {
            Window::Latest => {
                let (messages, more) = room.older(&history, i64::MAX, 50)?;
                (messages, more, false)
            }
            Window::Around(anchor) => {
                if room
                    .message(anchor)?
                    .is_none_or(|message| message["deleted"] == true)
                {
                    return Ok(None);
                }
                let (mut messages, more) = room.older(&history, anchor, 20)?;
                let (rest, newer) = room.newer(anchor, 21)?;
                messages.extend(rest);
                (messages, more, newer)
            }
            Window::Before(message) => {
                let (messages, more) = if history.reaches(message) {
                    room.older(&history, message, 50)?
                } else {
                    return Ok(None);
                };
                if messages.is_empty() && more {
                    return Ok(None);
                }
                (messages, more, false)
            }
            Window::After(message) => {
                if !history.reaches(message) {
                    return Ok(None);
                }
                let (messages, more) = room.newer(message.saturating_add(1), 50)?;
                (messages, more, more)
            }
        };
        let mut page = json!({"has_more":has_more,"has_newer":has_newer,"hidden":false,
            "visible_after":history.visible_after,"first_unread":null});
        page["messages"] = messages.into();
        page["read_positions"] = history.positions;
        Ok(Some(page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: i64, revision: i64, text: &str) -> Value {
        json!({"id":id,"conversation":7,"from":id,"username":format!("u{id}"),"nickname":"","revision":revision,
            "content":"message","text":text,"deleted":false,"edited_at":null,"has_avatar":false,"avatar_revision":0,
            "reaction_revision":0,"reactions":[],"reply":null})
    }

    fn store(dir: &std::path::Path) -> Store {
        let mut store = Store::at(dir).unwrap();
        store.login(1, None).unwrap();
        store
    }

    fn latest(store: &Store) -> Vec<Value> {
        let page = store.page(7, Window::Latest).unwrap().unwrap();
        page["messages"].as_array().unwrap().clone()
    }

    #[test]
    fn only_the_copy_skips_waiting_for_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let mode = |db: &Connection| -> i64 {
            db.pragma_query_value(None, "synchronous", |r| r.get(0))
                .unwrap()
        };
        assert_eq!(store.copying(|db| Ok(mode(db))).unwrap(), 1);
        assert_eq!(mode(&store.db), 2);
        let failed = store.copying(|db| db.execute("无效", []));
        assert!(failed.is_err());
        assert_eq!(mode(&store.db), 2);
    }

    #[test]
    fn names_and_quotes_follow_their_source() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let mut reply = message(3, 3, "回复");
        reply["reply"] = json!({"id":2,"from":2,"username":"u2","nickname":"","text":"原文","edited_at":null,"deleted":false});
        let page = json!({"revision":5,"reset":true,"has_more":true,"messages":[message(2,2,"原文"),reply]});
        assert!(store.save_changes(7, 0, &page).unwrap());
        let person =
            json!({"id":2,"username":"u2","nickname":"新名","avatar_revision":4,"has_avatar":true});
        store
            .save_sync(0, &Replica::default(), &[], &[], &[person])
            .unwrap();
        let rows = latest(&store);
        assert_eq!(rows[0]["nickname"], "新名");
        assert_eq!(rows[0]["avatar_revision"], 4);
        assert_eq!(rows[0]["has_avatar"], true);
        assert_eq!(rows[1]["nickname"], "");
        assert_eq!(rows[1]["reply"]["nickname"], "新名");

        let mut removed = message(2, 8, "");
        removed["deleted"] = true.into();
        store.save_message(&removed, None).unwrap();
        store.save_message(&message(2, 6, "过期"), None).unwrap();
        let rows = latest(&store);
        assert_eq!(rows[0]["deleted"], true);
        assert_eq!(rows[1]["reply"]["deleted"], true);
        assert_eq!(rows[1]["reply"]["text"], "");
    }

    #[test]
    fn cleared_messages_are_no_longer_quoted() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let quoting = |id: i64, quoted: i64| {
            let mut reply = message(id, id, "回复");
            reply["reply"] = json!({"id":quoted,"from":1,"username":"u1","nickname":"","text":"原文","edited_at":null,"deleted":false});
            reply
        };
        let rows = [
            message(1, 1, "原文"),
            message(2, 2, "原文"),
            quoting(3, 1),
            quoting(4, 2),
            quoting(5, 3),
        ];
        let page = json!({"revision":5,"reset":true,"has_more":false,"messages":rows});
        store.save_changes(7, 0, &page).unwrap();
        store.clear_history(7, 1).unwrap();
        let rows = latest(&store);
        assert_eq!(rows[1]["reply"], Value::Null, "本机清除");
        assert_eq!(rows[2]["reply"]["text"], "原文");
        let page = json!({"revision":6,"reset":false,"visible_after":2,"messages":[]});
        store.save_changes(7, 5, &page).unwrap();
        let rows = latest(&store);
        assert_eq!(rows[1]["reply"], Value::Null, "其他设备清除");
        assert_eq!(rows[2]["reply"]["id"], 3);
    }

    #[test]
    fn a_renamed_author_is_renamed_in_forwarded_messages() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let mut forwarded = message(3, 3, "转发");
        forwarded["forwarded_user"] = 2.into();
        forwarded["forwarded_from"] = "旧名".into();
        let page = json!({"revision":5,"reset":true,"has_more":false,"messages":[message(1,1,"一"),forwarded]});
        store.save_changes(7, 0, &page).unwrap();
        for (nickname, shown) in [("新名", "新名"), ("", "u2")] {
            let person = json!({"id":2,"username":"u2","nickname":nickname,"avatar_revision":0,"has_avatar":false});
            store
                .save_sync(0, &Replica::default(), &[], &[], &[person])
                .unwrap();
            let rows = latest(&store);
            assert_eq!(rows[1]["forwarded_from"], shown);
            assert!(rows[0].get("forwarded_from").is_none());
        }
    }

    #[test]
    fn two_windows_of_one_account_share_the_local_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut stores = [store(dir.path()), store(dir.path())];
        let page =
            json!({"revision":5,"reset":true,"has_more":false,"messages":[message(1,1,"一")]});
        assert!(stores[0].save_changes(7, 0, &page).unwrap());
        std::thread::scope(|scope| {
            for (first, store) in stores.iter_mut().enumerate() {
                scope.spawn(move || {
                    for id in 0..200 {
                        let id = 2 + first as i64 + 2 * id;
                        store.save_message(&message(id, id, "并发"), None).unwrap();
                    }
                });
            }
        });
        assert_eq!(latest(&stores[0]).last().unwrap()["id"], 401);

        let replica = |revision| Replica {
            epoch: "a".into(),
            revision,
            ..Replica::default()
        };
        let entry = json!({"id":7,"revision":5});
        let [first, second] = &mut stores;
        first.save_sync(0, &replica(5), &[entry], &[], &[]).unwrap();
        first.forget(false).unwrap();
        let entry = json!({"id":8,"revision":9});
        second
            .save_message(&message(500, 9, ""), Some(&entry))
            .unwrap();
        second
            .save_sync(5, &replica(9), &[entry], &[], &[])
            .unwrap();
        assert_eq!(
            second.replica().unwrap().0.revision,
            0,
            "不能只留下一部分会话"
        );
        second.save_sync(0, &replica(9), &[], &[], &[]).unwrap();
        assert!(second.replica().unwrap().1.is_empty());
    }

    #[test]
    fn changes_outside_the_local_range_leave_no_gap() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        store
            .save_message(&message(4, 4, "没有游标"), None)
            .unwrap();
        assert!(store.page(7, Window::Latest).unwrap().is_none());
        let page =
            json!({"revision":5,"reset":true,"has_more":true,"messages":[message(8,5,"八")]});
        assert!(store.save_changes(7, 0, &page).unwrap());
        store.save_message(&message(2, 6, "旧消息"), None).unwrap();
        let delta =
            json!({"revision":9,"reset":false,"messages":[message(3,7,"旧"),message(9,8,"九")]});
        assert!(store.save_changes(7, 5, &delta).unwrap());
        let ids: Vec<_> = latest(&store).iter().map(|m| int(&m["id"])).collect();
        assert_eq!(ids, [8, 9]);
        assert!(store.page(7, Window::Before(8)).unwrap().is_none());
        store.drop_replica().unwrap();
        assert!(
            !store.save_changes(7, 9, &delta).unwrap(),
            "清除后不能再接上旧游标"
        );
    }

    #[test]
    fn a_reset_keeps_only_newer_live_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let first = json!({"revision":5,"reset":true,"has_more":false,
            "messages":[message(1,1,"一"),message(2,5,"二")]});
        store.save_changes(7, 0, &first).unwrap();
        store
            .save_message(&message(1, 30, "范围之前"), None)
            .unwrap();
        store.save_message(&message(90, 40, "实时"), None).unwrap();
        let reset =
            json!({"revision":20,"reset":true,"has_more":true,"messages":[message(80,19,"八十")]});
        store.save_changes(7, 5, &reset).unwrap();
        let ids: Vec<_> = latest(&store).iter().map(|m| int(&m["id"])).collect();
        assert_eq!(ids, [80, 90]);
    }

    #[test]
    fn reactions_and_votes_survive_an_older_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(dir.path());
        let mut poll = message(8, 5, "选哪个");
        poll["content"] = "poll".into();
        poll["poll"] = json!({"revision":1});
        let page = json!({"revision":5,"reset":true,"has_more":true,"messages":[poll]});
        store.save_changes(7, 0, &page).unwrap();
        store
            .save_activity(
                7,
                &json!({"message":8,"revision":7,"summary":{"revision":2}}),
            )
            .unwrap();
        store
            .save_activity(7, &json!({"message":8,"revision":8,"reaction_revision":1,"reactions":[{"emoji":"👍"}]}))
            .unwrap();
        poll["revision"] = 6.into();
        poll["text"] = "改题".into();
        let delta = json!({"revision":6,"reset":false,"messages":[poll]});
        store.save_changes(7, 5, &delta).unwrap();
        let row = &latest(&store)[0];
        assert_eq!(row["text"], "改题");
        assert_eq!(row["poll"]["revision"], 2);
        assert_eq!(row["reactions"][0]["emoji"], "👍");
    }
}
