mod local;

use crate::{Draft, OutboxState, Pending, Upload};
use directories::ProjectDirs;
pub use local::{Replica, Window};
use rusqlite::{Connection, Result, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

pub enum RoomRejection {
    Restricted(i64),
    Unavailable,
    Removed,
}

pub struct Store {
    db: Connection,
    user: i64,
    token: Option<String>,
}

/// 只有当前用户可以进入的目录。
/// 账号目录下保存聊天图片的目录名。
pub const PICTURES: &str = "pictures";

/// 创建只有当前系统用户能访问的目录。
pub fn private_directory(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(dir)
}

fn digest(token: &str) -> String {
    format!("{:x}", Sha256::digest(token))
}

// 录音先于任务记录删除：中途退出时任务仍在列表中，可以再次移除。
fn remove_recording(upload: &Upload) -> Result<()> {
    match upload.recording().map(fs::remove_file) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
        }
        _ => Ok(()),
    }
}

impl Store {
    pub fn directory(server: &str, username: &str) -> Result<PathBuf, String> {
        let dirs =
            ProjectDirs::from("io.github", "gyl30", "chat-rust").ok_or("找不到本地数据目录")?;
        let key = Sha256::digest(format!("{server}\0{username}"));
        Ok(dirs.data_local_dir().join(format!("{key:x}")))
    }

    pub fn open(server: &str, username: &str) -> Result<Self, String> {
        Self::at(&Self::directory(server, username)?).map_err(|e| format!("无法打开本地数据：{e}"))
    }

    pub(crate) fn at(dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        private_directory(dir)?;
        let path = dir.join("local.sqlite");
        options.create(true).append(true).open(&path)?;
        Self::initialize(Connection::open(path)?)
    }

    fn initialize(mut db: Connection) -> Result<Self, Box<dyn std::error::Error>> {
        // 预写日志让频繁的小事务只需一次落盘。
        db.pragma_update(None, "journal_mode", "wal")?;
        // 先读后写的事务若中途才取写锁，另一个窗口刚写过时会直接失败而不等待。
        db.set_transaction_behavior(TransactionBehavior::Immediate);
        db.execute_batch(
            "
            PRAGMA secure_delete=ON;
            CREATE TABLE IF NOT EXISTS installation (
                id INTEGER PRIMARY KEY CHECK(id=1), secret TEXT NOT NULL, token TEXT
            );
            CREATE TABLE IF NOT EXISTS ended_logins (digest TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS outbox (
                seq INTEGER PRIMARY KEY, user INTEGER NOT NULL, client_id INTEGER UNIQUE NOT NULL,
                payload TEXT NOT NULL, failure TEXT, failure_code INTEGER, created INTEGER
            );
            CREATE INDEX IF NOT EXISTS outbox_ready ON outbox(
                user,seq,coalesce(json_extract(payload,'$.conversation'),0)
            ) WHERE failure IS NULL;
            CREATE TABLE IF NOT EXISTS transfers (
                user INTEGER NOT NULL, client_id INTEGER NOT NULL, payload TEXT NOT NULL,
                PRIMARY KEY(user,client_id)
            );
            CREATE TABLE IF NOT EXISTS drafts (
                user INTEGER NOT NULL, conversation INTEGER NOT NULL, edited INTEGER NOT NULL,
                payload TEXT NOT NULL, dirty INTEGER NOT NULL,
                PRIMARY KEY(user,conversation)
            );",
        )?;
        db.execute_batch(local::SCHEMA)?;
        let migration = db.transaction()?;
        if !migration.column_exists(None, "installation", "user")? {
            migration.execute("ALTER TABLE installation ADD COLUMN user INTEGER", [])?;
        }
        if !migration.column_exists(None, "outbox", "failure_code")? {
            migration.execute("ALTER TABLE outbox ADD COLUMN failure_code INTEGER", [])?;
        }
        if !migration.column_exists(None, "outbox", "created")? {
            migration.execute("ALTER TABLE outbox ADD COLUMN created INTEGER", [])?;
        }
        migration.commit()?;
        db.execute(
            "DELETE FROM transfers WHERE json_extract(payload, '$.temporary') = 1",
            [],
        )?;
        let secret = Sha256::digest(rand::random::<[u8; 32]>());
        db.execute(
            "INSERT OR IGNORE INTO installation(id,secret) VALUES(1,?1)",
            [format!("{secret:x}")],
        )?;
        Ok(Self {
            db,
            user: 0,
            token: None,
        })
    }

    // 每次用密码登录都有独立的凭证，磁盘上只留最近一份；重连使用本实例自己的凭证。
    pub fn credentials(&mut self) -> Result<(String, Option<String>)> {
        if self.token.is_none() {
            self.token = self
                .db
                .query_row("SELECT token FROM installation", [], |r| r.get(0))?;
        }
        let digest = self.token.as_deref().map(digest);
        self.db.query_row(
            "SELECT secret,EXISTS(SELECT 1 FROM ended_logins WHERE digest=?1) FROM installation",
            [digest],
            |r| {
                let ended: bool = r.get(1)?;
                Ok((r.get(0)?, self.token.clone().filter(|_| !ended)))
            },
        )
    }

    /// 选中上次登录的用户，没有可用的登录凭证时返回空。
    pub fn last_user(&mut self) -> Result<Option<i64>> {
        if self.credentials()?.1.is_none() {
            return Ok(None);
        }
        let user: Option<i64> = self
            .db
            .query_row("SELECT user FROM installation", [], |r| r.get(0))?;
        self.user = user.unwrap_or_default();
        Ok(user)
    }

    pub fn login(&mut self, user: i64, token: Option<&str>) -> Result<()> {
        self.user = user;
        self.db.execute(
            "UPDATE installation SET user=?1 WHERE user IS NOT ?1",
            [user],
        )?;
        if let Some(token) = token {
            self.db
                .execute("UPDATE installation SET token=?1", [token])?;
            self.token = Some(token.into());
        }
        Ok(())
    }

    pub fn forget(&mut self, delete: bool) -> Result<()> {
        if delete {
            for upload in self.uploads()? {
                remove_recording(&upload)?;
            }
            if let Some(dir) = self.db.path().and_then(|path| Path::new(path).parent()) {
                let _ = fs::remove_dir_all(dir.join(PICTURES));
            }
        }
        let tx = self.db.transaction()?;
        // 共用这份凭证的其他实例也不能再用它重连，即使服务器没有收到撤销请求。
        if let Some(token) = &self.token {
            tx.execute(
                "INSERT OR IGNORE INTO ended_logins(digest) VALUES(?1)",
                [digest(token)],
            )?;
            tx.execute("UPDATE installation SET token=NULL WHERE token=?1", [token])?;
        }
        local::wipe(&tx, self.user)?;
        if delete {
            tx.execute("UPDATE installation SET token=NULL", [])?;
            tx.execute("DELETE FROM outbox WHERE user=?1", [self.user])?;
            tx.execute("DELETE FROM transfers WHERE user=?1", [self.user])?;
            tx.execute("DELETE FROM drafts WHERE user=?1", [self.user])?;
        }
        tx.commit()?;
        self.token = None;
        // 日志中仍有已删除的正文。其他实例正在读取时留给它们清理。
        self.db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }

    pub fn track(&self, upload: &Upload) -> Result<()> {
        self.db.execute(
            "INSERT INTO transfers(user,client_id,payload) VALUES(?1,?2,?3)
            ON CONFLICT(user,client_id) DO UPDATE SET payload=excluded.payload",
            params![self.user, upload.id, serde_json::json!(upload)],
        )?;
        Ok(())
    }

    pub fn forget_upload(&self, id: i64) -> Result<()> {
        if let Some(upload) = self.uploads()?.iter().find(|u| u.id == id) {
            remove_recording(upload)?;
        }
        self.db.execute(
            "DELETE FROM transfers WHERE user=?1 AND client_id=?2",
            [self.user, id],
        )?;
        Ok(())
    }

    pub fn uploads(&self) -> Result<Vec<Upload>> {
        self.db
            .prepare("SELECT payload FROM transfers WHERE user=?1 ORDER BY rowid")?
            .query_map([self.user], |r| {
                serde_json::from_str(&r.get::<_, String>(0)?).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })
            })?
            .collect()
    }

    pub fn enqueue(&mut self, params: &serde_json::Value, consumed: Option<&Draft>) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO outbox(user,client_id,payload,created)
             VALUES(?1,?2,?3,CAST(unixepoch('subsec')*1000 AS INTEGER))",
            params![self.user, params["client_id"].as_i64(), params],
        )?;
        if let Some(d) = consumed {
            let empty = Draft {
                conversation: d.conversation,
                edited: d.edited.saturating_add(1),
                ..Draft::default()
            };
            tx.execute("INSERT INTO drafts(user,conversation,edited,payload,dirty) VALUES(?1,?2,?3,?4,1)
                        ON CONFLICT(user,conversation) DO UPDATE SET edited=excluded.edited,payload=excluded.payload,dirty=1
                        WHERE drafts.edited<excluded.edited",
                params![self.user,empty.conversation,empty.edited,serde_json::json!(empty)])?;
        }
        tx.commit()
    }

    pub fn pending(&self) -> Result<Vec<Pending>> {
        self.db
            .prepare(
                "SELECT client_id,payload,failure,created FROM outbox WHERE user=?1 ORDER BY seq",
            )?
            .query_map([self.user], |r| {
                Ok(Pending {
                    id: r.get(0)?,
                    params: r.get(1)?,
                    state: r
                        .get::<_, Option<String>>(2)?
                        .map_or(OutboxState::Queued, OutboxState::Failed),
                    created: r.get(3)?,
                })
            })?
            .collect()
    }

    pub fn ready(&self, busy: &[i64], limit: usize) -> Result<Vec<serde_json::Value>> {
        // 按队列顺序只读索引，取够空闲会话后停止。游标保持同一个读快照。
        let mut candidates = self.db.prepare_cached(
            "SELECT seq,coalesce(json_extract(payload,'$.conversation'),0)
             FROM outbox INDEXED BY outbox_ready
             WHERE user=?1 AND failure IS NULL ORDER BY seq",
        )?;
        let mut payload = self
            .db
            .prepare_cached("SELECT payload FROM outbox WHERE seq=?")?;
        let mut rows = candidates.query([self.user])?;
        let mut rooms: std::collections::HashSet<_> = busy.iter().copied().collect();
        let mut ready = Vec::new();
        while ready.len() < limit
            && let Some(row) = rows.next()?
        {
            if rooms.insert(row.get(1)?) {
                ready.push(payload.query_row([row.get::<_, i64>(0)?], |r| r.get(0))?);
            }
        }
        Ok(ready)
    }

    pub fn reject_room(&self, room: i64, reason: &str, rejection: RoomRejection) -> Result<bool> {
        let (code, clear_reply, include_failed) = match rejection {
            RoomRejection::Restricted(code) => (code, false, false),
            RoomRejection::Unavailable => (-32006, true, false),
            RoomRejection::Removed => (-32006, true, true),
        };
        let changed = self.db.execute(
            "UPDATE outbox SET failure=?3, failure_code=?4,
                payload=CASE WHEN ?5 THEN json_remove(payload,'$.reply_to') ELSE payload END
             WHERE user=?1 AND json_extract(payload,'$.conversation')=?2 AND (?6 OR failure IS NULL)",
            params![self.user, room, reason, code, clear_reply, include_failed],
        )?;
        Ok(changed != 0)
    }

    pub fn has_muted(&self) -> Result<bool> {
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE user=?1 AND failure_code=-32015 AND failure IS NOT NULL)",
            [self.user],
            |row| row.get(0),
        )
    }

    pub fn reconcile_muted(&self, rooms: &[i64]) -> Result<bool> {
        let changed = self.db.execute(
            "UPDATE outbox SET failure='会话不可用', failure_code=-32006,
                payload=json_remove(payload,'$.reply_to')
             WHERE user=?1 AND failure_code=-32015 AND failure IS NOT NULL
               AND json_extract(payload,'$.conversation') NOT IN (SELECT value FROM json_each(?2))",
            params![self.user, serde_json::json!(rooms)],
        )?;
        Ok(changed != 0)
    }

    pub fn remove(&self, id: i64) -> Result<bool> {
        let changed = self.db.execute(
            "DELETE FROM outbox WHERE user=?1 AND client_id=?2",
            [self.user, id],
        )?;
        Ok(changed != 0)
    }

    pub fn retry(&self, id: i64) -> Result<bool> {
        let changed = self.db.execute(
            "UPDATE outbox SET failure=NULL, failure_code=NULL WHERE user=?1 AND client_id=?2 AND failure IS NOT NULL",
            [self.user, id],
        )?;
        Ok(changed != 0)
    }

    pub fn failure(&self, id: i64, reason: &str, code: Option<i64>) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET failure=?3, failure_code=?4 WHERE user=?1 AND client_id=?2 AND failure IS NULL",
            params![self.user, id, reason, code],
        )?;
        Ok(())
    }

    pub fn save(&self, d: &Draft, dirty: bool) -> Result<()> {
        self.db.execute("INSERT INTO drafts(user,conversation,edited,payload,dirty) VALUES(?1,?2,?3,?4,?5)
            ON CONFLICT(user,conversation) DO UPDATE SET edited=excluded.edited,payload=excluded.payload,dirty=excluded.dirty
            WHERE drafts.edited<=excluded.edited",
            params![self.user,d.conversation,d.edited,serde_json::json!(d),dirty])?;
        Ok(())
    }

    pub fn adjust_draft(&self, submitted: i64, draft: &Draft) -> Result<bool> {
        let changed = self.db.execute(
            "UPDATE drafts SET edited=?1,payload=?2,dirty=0
             WHERE user=?3 AND conversation=?4 AND dirty=1 AND edited=?5",
            params![
                draft.edited,
                serde_json::json!(draft),
                self.user,
                draft.conversation,
                submitted
            ],
        )?;
        Ok(changed != 0)
    }

    pub fn drafts(&self, only_dirty: bool) -> Result<Vec<serde_json::Value>> {
        self.db
            .prepare("SELECT payload FROM drafts WHERE user=?1 AND (dirty OR NOT ?2)")?
            .query_map(params![self.user, only_dirty], |r| r.get(0))?
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_outbox_preserves_failed_and_queued_messages() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("local.sqlite")).unwrap();
        db.execute_batch(r#"
            CREATE TABLE outbox(
                seq INTEGER PRIMARY KEY, user INTEGER NOT NULL, client_id INTEGER UNIQUE NOT NULL,
                payload TEXT NOT NULL, failure TEXT
            );
            INSERT INTO outbox VALUES
                (1,1,7,'{"conversation":12,"text":"旧消息","reply_to":3,"client_id":7}', '群聊禁言，解除后可手动重试'),
                (2,1,8,'{"conversation":12,"text":"待发送","client_id":8}',NULL);
        "#).unwrap();
        drop(db);
        for _ in 0..2 {
            let mut store = Store::at(dir.path()).unwrap();
            store.login(1, None).unwrap();
            assert!(!store.has_muted().unwrap());
            let items = store.pending().unwrap();
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].params["reply_to"], 3);
            assert!(items[0].failure().is_some());
            assert_eq!(items[0].created, None);
            assert_eq!(items[1].state, OutboxState::Queued);
            assert_eq!(store.ready(&[], 1).unwrap()[0]["text"], "待发送");
        }
    }

    #[test]
    fn a_database_without_local_copies_keeps_login_outbox_and_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(dir.path().join("local.sqlite")).unwrap();
        db.execute_batch(r#"
            CREATE TABLE installation(id INTEGER PRIMARY KEY CHECK(id=1),secret TEXT NOT NULL,token TEXT);
            CREATE TABLE ended_logins(digest TEXT PRIMARY KEY);
            CREATE TABLE outbox(seq INTEGER PRIMARY KEY,user INTEGER NOT NULL,client_id INTEGER UNIQUE NOT NULL,
                payload TEXT NOT NULL,failure TEXT,failure_code INTEGER,created INTEGER);
            CREATE TABLE transfers(user INTEGER NOT NULL,client_id INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(user,client_id));
            CREATE TABLE drafts(user INTEGER NOT NULL,conversation INTEGER NOT NULL,edited INTEGER NOT NULL,
                payload TEXT NOT NULL,dirty INTEGER NOT NULL,PRIMARY KEY(user,conversation));
            INSERT INTO installation VALUES(1,'secret','token');
            INSERT INTO outbox VALUES(1,4,7,'{"conversation":12,"text":"待发送","client_id":7}',NULL,NULL,9);
            INSERT INTO drafts VALUES(4,12,3,'{"conversation":12,"text":"草稿","edited":3}',1);
        "#).unwrap();
        drop(db);
        let mut store = Store::at(dir.path()).unwrap();
        assert_eq!(
            store.credentials().unwrap(),
            ("secret".into(), Some("token".into()))
        );
        assert_eq!(store.last_user().unwrap(), None);
        store.login(4, None).unwrap();
        assert_eq!(store.last_user().unwrap(), Some(4));
        assert_eq!(store.pending().unwrap()[0].params["text"], "待发送");
        assert_eq!(store.drafts(true).unwrap()[0]["text"], "草稿");
        assert!(store.replica().unwrap().1.is_empty());
    }

    #[test]
    fn clock_adjustment_only_confirms_the_submitted_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::at(dir.path()).unwrap();
        store.login(1, None).unwrap();
        let mut local = Draft {
            conversation: 7,
            text: "时钟超前".into(),
            edited: 1_000,
            ..Draft::default()
        };
        let corrected = Draft {
            edited: 100,
            ..local.clone()
        };
        store.save(&local, true).unwrap();
        assert!(store.adjust_draft(local.edited, &corrected).unwrap());
        assert!(store.drafts(true).unwrap().is_empty());
        assert_eq!(store.drafts(false).unwrap(), [json!(corrected)]);

        local.edited += 1;
        local.text = "继续输入".into();
        store.save(&local, true).unwrap();
        assert!(!store.adjust_draft(1_000, &corrected).unwrap());
        assert_eq!(store.drafts(true).unwrap(), [json!(local)]);
    }

    #[test]
    fn draft_clear_survives_logout_and_account_deletion_is_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::at(dir.path()).unwrap();
        let mut draft = Draft {
            conversation: 7,
            text: "本机草稿".into(),
            edited: 42,
            ..Draft::default()
        };
        for user in [1, 2] {
            store.login(user, None).unwrap();
            store.save(&draft, true).unwrap();
        }
        draft.text.clear();
        store.save(&draft, false).unwrap();
        store.forget(false).unwrap();
        drop(store);

        let mut store = Store::at(dir.path()).unwrap();
        store.login(2, None).unwrap();
        assert_eq!(store.drafts(false).unwrap(), [json!(draft)]);
        assert!(store.drafts(true).unwrap().is_empty());
        store.forget(true).unwrap();
        assert!(store.drafts(false).unwrap().is_empty());
        store.login(1, None).unwrap();
        assert_eq!(store.drafts(true).unwrap()[0]["text"], "本机草稿");
    }

    #[test]
    fn queued_message_survives_restart_without_erasing_later_draft() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::at(dir.path()).unwrap();
        store.login(2, Some("token")).unwrap();
        let draft = Draft {
            conversation: 1,
            edited: 1,
            text: "发送".into(),
            ..Draft::default()
        };
        let params = json!({"conversation":1,"client_id":10,"text":"发送"});
        store
            .save(
                &Draft {
                    edited: 3,
                    text: "新草稿".into(),
                    ..draft.clone()
                },
                true,
            )
            .unwrap();
        store.enqueue(&params, Some(&draft)).unwrap();
        drop(store);
        let mut store = Store::at(dir.path()).unwrap();
        store.login(3, None).unwrap();
        assert!(store.pending().unwrap().is_empty());
        store.login(2, None).unwrap();
        assert_eq!(store.drafts(true).unwrap()[0]["text"], "新草稿");
        assert_eq!(store.ready(&[], 1).unwrap(), [params]);
        store.remove(10).unwrap();
        assert!(store.ready(&[], 1).unwrap().is_empty());
    }
}

#[cfg(test)]
mod properties;
