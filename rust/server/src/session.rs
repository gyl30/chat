use crate::{
    Database, Error, RpcResult, account, attachments, avatar, contacts, conversations, messages,
    now,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
};
use tokio::sync::{mpsc, watch};

const UNAUTHENTICATED: Error = Error::Rpc(-32001, "Authentication required");
const ACTIVITY_INTERVAL: i64 = 60_000;

pub struct Login {
    pub user: i64,
    pub id: i64,
    pub expires: i64,
    pub username: String,
    pub device: String,
    pub seen: AtomicI64,
}

impl Login {
    /// 到了该刷新活动时间的时刻，返回新的时间。
    pub fn touch(db: &Connection, id: i64, seen: i64, time: i64) -> Result<i64, Error> {
        if seen > time - ACTIVITY_INTERVAL {
            return Ok(seen);
        }
        db.prepare_cached("UPDATE login_sessions SET last_seen=? WHERE id=?")?
            .execute([time, id])?;
        Ok(time)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Connected,
    Revoked,
    Overloaded,
}

pub struct Peer {
    pub login: Login,
    pub events: mpsc::Sender<Value>,
    pub close: watch::Sender<Status>,
}

impl Peer {
    pub fn send(&self, event: &Value) {
        if self.login.expires <= now() {
            self.close.send_replace(Status::Revoked);
        } else if self.active() && self.events.try_send(event.clone()).is_err() {
            self.close.send_replace(Status::Overloaded);
        }
    }
    fn active(&self) -> bool {
        *self.close.borrow() == Status::Connected
            && !self.events.is_closed()
            && self.login.expires > now()
    }

    /// 返回数据库中的最近活动时间。
    fn verify(&self, db: &Connection, time: i64) -> Result<i64, Error> {
        let seen = db
            .prepare_cached(
                "SELECT last_seen FROM login_sessions WHERE id=? AND revoked_at IS NULL AND created_at>?",
            )?
            .query_row([self.login.id, time - account::LIFETIME], |r| r.get(0))
            .optional()?;
        seen.ok_or_else(|| {
            self.close.send_replace(Status::Revoked);
            account::EXPIRED
        })
    }
}

pub async fn read<T: Send + 'static>(
    db: &Database,
    id: u64,
    peer: &Arc<Peer>,
    work: impl FnOnce(&View<'_>) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    if peer.login.seen.load(Relaxed) <= now() - ACTIVITY_INTERVAL {
        db.run(move |s| s.transaction(id, |_| Ok(()))).await?;
    }
    let peer = peer.clone();
    db.read(move |db| {
        if !peer.active() {
            return Err(UNAUTHENTICATED);
        }
        let snapshot = db.transaction()?;
        peer.verify(&snapshot, now())?;
        work(&View {
            db: &snapshot,
            user: peer.login.user,
            login: peer.login.id,
        })
    })
    .await
}

#[derive(Default)]
pub(crate) struct Peers {
    connections: HashMap<u64, Arc<Peer>>,
    by_user: HashMap<i64, Vec<u64>>,
}

impl Peers {
    pub fn insert(&mut self, id: u64, peer: impl Into<Arc<Peer>>) {
        let peer = peer.into();
        self.remove(id);
        self.by_user.entry(peer.login.user).or_default().push(id);
        self.connections.insert(id, peer);
    }

    fn remove(&mut self, id: u64) -> Option<Arc<Peer>> {
        let peer = self.connections.remove(&id)?;
        let user = peer.login.user;
        if let Some(ids) = self.by_user.get_mut(&user) {
            ids.retain(|&other| other != id);
            if ids.is_empty() {
                self.by_user.remove(&user);
            }
        }
        Some(peer)
    }

    pub fn for_user(&self, user: i64) -> impl Iterator<Item = (u64, &Peer)> {
        self.by_user
            .get(&user)
            .into_iter()
            .flatten()
            .map(|id| (*id, &*self.connections[id]))
    }
}

pub struct State {
    pub db: Connection,
    pub peers: Peers,
    avatars: HashMap<u64, avatar::Upload>,
    invites: conversations::InviteAttempts,
}

impl State {
    pub fn new(db: Connection) -> Self {
        Self {
            db,
            peers: Peers::default(),
            avatars: HashMap::new(),
            invites: Default::default(),
        }
    }

    pub fn disconnect(&mut self, id: u64) -> Result<(), Error> {
        self.avatars.remove(&id);
        if let Some(peer) = self.peers.remove(id) {
            let user = peer.login.user;
            let device = &peer.login.device;
            if !device.is_empty()
                && !self
                    .peers
                    .for_user(user)
                    .any(|(_, p)| p.login.device == *device)
            {
                self.db.execute("UPDATE attachment_uploads SET state='paused',touched=? WHERE user_id=? AND device=? AND state='active'", rusqlite::params![now(),user,device])?;
            }
            if self.peers.for_user(user).next().is_none() {
                self.presence(user, false)?;
            }
        }
        Ok(())
    }

    pub fn presence(&self, user: i64, online: bool) -> Result<(), Error> {
        let event = chat_protocol::notification("presence", json!({"user":user,"online":online}));
        let ids = self
            .db
            .prepare_cached("SELECT owner_id FROM contacts WHERE contact_id=?")?
            .query_map([user], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            for (_, peer) in self.peers.for_user(id) {
                peer.send(&event);
            }
        }
        Ok(())
    }

    pub fn transaction<T>(
        &mut self,
        id: u64,
        work: impl FnOnce(&mut Context<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let peer = self
            .peers
            .connections
            .get(&id)
            .filter(|p| p.active())
            .ok_or(UNAUTHENTICATED)?;
        let login = &peer.login;
        let db = self.db.transaction()?;
        let time = now();
        let seen = Login::touch(&db, login.id, peer.verify(&db, time)?, time)?;
        let mut ctx = Context {
            view: View {
                db: &db,
                user: login.user,
                login: login.id,
            },
            device: &login.device,
            username: &login.username,
            id,
            peers: &self.peers,
            events: vec![],
            revoked: vec![],
            avatars: &mut self.avatars,
            invite_attempts: &mut self.invites,
        };
        let result = work(&mut ctx)?;
        let Context {
            events, revoked, ..
        } = ctx;
        db.commit()?;
        login.seen.store(seen, Relaxed);
        if !revoked.is_empty() {
            for (&key, peer) in &self.peers.connections {
                if key != id && revoked.contains(&peer.login.id) {
                    peer.close.send_replace(Status::Revoked);
                }
            }
        }
        for event in events {
            for (key, peer) in self.peers.for_user(event.user) {
                if (event.include_sender || key != id) && !revoked.contains(&peer.login.id) {
                    peer.send(&event.value);
                }
            }
        }
        Ok(result)
    }
}

struct Event {
    user: i64,
    include_sender: bool,
    value: Value,
}

/// 只读请求能用到的全部内容：一个数据库快照和请求者的身份。
pub struct View<'a> {
    pub db: &'a Connection,
    pub user: i64,
    pub login: i64,
}

pub struct Context<'a> {
    view: View<'a>,
    pub username: &'a str,
    pub device: &'a str,
    pub id: u64,
    peers: &'a Peers,
    events: Vec<Event>,
    pub revoked: Vec<i64>,
    pub avatars: &'a mut HashMap<u64, avatar::Upload>,
    pub invite_attempts: &'a mut conversations::InviteAttempts,
}

impl<'a> Deref for Context<'a> {
    type Target = View<'a>;

    fn deref(&self) -> &View<'a> {
        &self.view
    }
}

impl Context<'_> {
    pub fn notify(&mut self, user: i64, method: &str, params: Value) {
        self.events.push(Event {
            user,
            include_sender: false,
            value: chat_protocol::notification(method, params),
        });
    }
    pub fn notify_all(&mut self, user: i64, method: &str, params: Value) {
        self.events.push(Event {
            user,
            include_sender: true,
            value: chat_protocol::notification(method, params),
        });
    }
    pub fn members(&self, conversation: i64) -> Result<Vec<i64>, Error> {
        Ok(self
            .db
            .prepare_cached("SELECT user_id FROM conversation_members WHERE conversation_id=?")?
            .query_map([conversation], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn online(&self, user: i64) -> bool {
        self.peers.for_user(user).any(|(_, p)| p.active())
    }
    pub fn broadcast(
        &mut self,
        conversation: i64,
        method: &str,
        params: Value,
    ) -> Result<bool, Error> {
        let mut delivered = false;
        for user in self.members(conversation)? {
            if self
                .peers
                .for_user(user)
                .any(|(id, p)| id != self.id && p.active())
            {
                delivered = true;
                self.notify(user, method, params.clone());
            }
        }
        Ok(delivered)
    }
    pub fn changed(&mut self, conversation: i64) -> Result<(), Error> {
        self.broadcast(
            conversation,
            "conversation",
            json!({"conversation":conversation}),
        )?;
        Ok(())
    }
}

/// 只读函数在读线程的快照上执行，其余函数在唯一的写线程上执行。
pub enum Handler {
    Read(fn(&View<'_>, &str, &Value) -> RpcResult),
    Write(fn(&mut Context<'_>, &str, &Value) -> RpcResult),
}

pub fn route(method: &str) -> Result<Handler, Error> {
    use Handler::{Read, Write};
    Ok(match method {
        "list_login_sessions" => Read(account::sessions),
        "revoke_login_session" | "revoke_other_login_sessions" | "logout_session" => {
            Write(account::handle)
        }
        "get_friend_requests"
        | "get_user_profile"
        | "get_contacts"
        | "list_blocked_users"
        | "search_users" => Read(contacts::read),
        "send_friend_request"
        | "respond_friend_request"
        | "remove_contact"
        | "set_user_profile"
        | "set_friend_remark"
        | "move_friend"
        | "create_friend_group"
        | "rename_friend_group"
        | "delete_friend_group"
        | "block_user"
        | "unblock_user"
        | "get_presence" => Write(contacts::handle),
        "get_avatar" => Read(avatar::read),
        "begin_avatar_upload"
        | "upload_avatar_chunk"
        | "finish_avatar_upload"
        | "cancel_avatar_upload"
        | "clear_avatar" => Write(avatar::handle),
        "get_attachment" => Read(attachments::download),
        "get_message_bookmark"
        | "list_message_bookmarks"
        | "get_poll"
        | "get_poll_voters"
        | "get_forwarded_messages"
        | "get_messages"
        | "search_messages"
        | "search_all_messages"
        | "message_search_scopes" => Read(messages::read),
        "edit_message"
        | "delete_message"
        | "set_message_reaction"
        | "set_message_bookmark"
        | "vote_poll"
        | "close_poll"
        | "send_message" => Write(messages::handle),
        "list_channels" => Read(conversations::channels::list),
        "create_channel" | "subscribe_channel" | "unsubscribe_channel" | "delete_channel" => {
            Write(conversations::channels::handle)
        }
        "get_members"
        | "get_group_invite"
        | "get_group_join_requests"
        | "get_conversations"
        | "get_drafts" => Read(conversations::read),
        "mark_conversations_read"
        | "set_notification_level"
        | "set_unread_mark"
        | "set_conversation_pinned"
        | "clear_history"
        | "hide_conversation"
        | "create_conversation_folder"
        | "rename_conversation_folder"
        | "delete_conversation_folder"
        | "reorder_conversation_folder"
        | "move_conversation_to_folder"
        | "open_direct_conversation"
        | "create_group"
        | "create_group_invite"
        | "revoke_group_invite"
        | "join_group"
        | "set_group_join_approval"
        | "respond_group_join_request"
        | "set_group_member_mute"
        | "set_group_mute"
        | "dissolve_group"
        | "set_group_admin"
        | "rename_group"
        | "invite_group_members"
        | "leave_group"
        | "transfer_group_owner"
        | "remove_group_member"
        | "pin_group_message"
        | "unpin_group_message"
        | "set_group_announcement"
        | "set_group_description"
        | "set_draft"
        | "mark_read"
        | "set_typing" => Write(conversations::handle),
        _ => return Err(Error::NotFound),
    })
}

/// 按路由执行一次请求，只读函数写入数据库时会失败。
#[cfg(test)]
pub fn call(state: &mut State, client: u64, method: &str, params: &Value) -> RpcResult {
    match route(method)? {
        Handler::Read(handler) => state.transaction(client, |ctx| {
            ctx.db.pragma_update(None, "query_only", true)?;
            let result = handler(ctx, method, params);
            ctx.db.pragma_update(None, "query_only", false)?;
            result
        }),
        Handler::Write(handler) => state.transaction(client, |ctx| handler(ctx, method, params)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    struct Server {
        db: Database,
        peer: Arc<Peer>,
        _inbox: mpsc::Receiver<Value>,
        _files: tempfile::TempDir,
    }

    async fn server() -> Server {
        let files = tempfile::tempdir().unwrap();
        let db = Database::start(&files.path().join("chat.sqlite")).unwrap();
        let (events, inbox) = mpsc::channel(8);
        let peer = Arc::new(Peer {
            login: Login {
                user: 1,
                id: 1,
                expires: now() + 300_000,
                username: "a".into(),
                device: String::new(),
                seen: now().into(),
            },
            events,
            close: watch::channel(Status::Connected).0,
        });
        let connected = peer.clone();
        db.run(move |s| {
            s.db.execute_batch(
                "INSERT INTO users(username,password_hash) VALUES('a',printf('%060d',1));
                INSERT INTO login_sessions(user_id,token_hash,installation,device_name,client_type,created_at,last_seen)
                    VALUES(1,printf('%064d',1),'','test','test',unixepoch()*1000,unixepoch()*1000);
                INSERT INTO conversations(kind,title,owner_id,activity) VALUES('channel','test',NULL,1);
                INSERT INTO conversation_members(conversation_id,user_id) VALUES(1,1);",
            )?;
            s.peers.insert(1, connected);
            Ok(())
        })
        .await
        .unwrap();
        Server {
            db,
            peer,
            _inbox: inbox,
            _files: files,
        }
    }

    impl Server {
        async fn sql(&self, sql: &'static str) {
            self.db
                .run(move |s| Ok(s.db.execute_batch(sql)?))
                .await
                .unwrap();
        }

        async fn drafts(&self) -> Result<i64, Error> {
            read(&self.db, 1, &self.peer, |view| {
                Ok(view
                    .db
                    .query_row("SELECT count(*) FROM conversation_drafts", [], |r| r.get(0))?)
            })
            .await
        }
    }

    const DRAFT: &str =
        "INSERT INTO conversation_drafts(user_id,conversation_id,body,edited_at) VALUES(1,1,'x',1)";

    #[tokio::test]
    async fn reads_finish_while_the_writer_and_another_read_are_busy() {
        let server = server().await;
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Arc::new(std::sync::Mutex::new(held));
        let (started, mut running) = mpsc::channel(2);
        let (gate, begun) = (held.clone(), started.clone());
        let write = server.db.run(move |s| {
            let tx = s.db.transaction()?;
            tx.execute_batch(DRAFT)?;
            begun.blocking_send(()).unwrap();
            let _ = gate.lock().unwrap().recv();
            Ok(tx.commit()?)
        });
        let slow = read(&server.db, 1, &server.peer, move |_| {
            started.blocking_send(()).unwrap();
            let _ = held.lock().unwrap().recv();
            Ok(())
        });
        let check = async {
            running.recv().await.unwrap();
            running.recv().await.unwrap();
            assert_eq!(server.drafts().await.unwrap(), 0);
            drop(release);
        };
        let (write, slow, ()) = tokio::join!(write, slow, check);
        write.unwrap();
        slow.unwrap();
        assert_eq!(server.drafts().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn each_read_sees_one_snapshot_and_cannot_write() {
        let server = server().await;
        let (seen, mut first) = mpsc::channel(1);
        let (resume, changed) = std::sync::mpsc::channel::<()>();
        let count = |view: &View<'_>| -> Result<i64, Error> {
            Ok(view
                .db
                .query_row("SELECT count(*) FROM conversation_drafts", [], |r| r.get(0))?)
        };
        let reading = read(&server.db, 1, &server.peer, move |view| {
            let before = count(view)?;
            seen.blocking_send(()).unwrap();
            changed.recv().unwrap();
            assert!(view.db.execute_batch(DRAFT).is_err());
            Ok((before, count(view)?))
        });
        let writing = async {
            first.recv().await.unwrap();
            server.sql(DRAFT).await;
            resume.send(()).unwrap();
        };
        let (counts, ()) = tokio::join!(reading, writing);
        assert_eq!(counts.unwrap(), (0, 0));
        assert_eq!(server.drafts().await.unwrap(), 1);
    }

    #[tokio::test]
    async fn reads_refresh_activity_and_stop_after_revocation() {
        let server = server().await;
        server.sql("UPDATE login_sessions SET last_seen=1").await;
        let last_seen = async || {
            server
                .db
                .run(|s| {
                    Ok(s.db
                        .query_row("SELECT last_seen FROM login_sessions", [], |r| {
                            r.get::<_, i64>(0)
                        })?)
                })
                .await
                .unwrap()
        };
        server.drafts().await.unwrap();
        assert_eq!(last_seen().await, 1);
        server.peer.login.seen.store(1, Relaxed);
        let start = now();
        server.drafts().await.unwrap();
        assert!(last_seen().await >= start);
        server.sql("UPDATE login_sessions SET last_seen=1").await;
        server.drafts().await.unwrap();
        assert_eq!(last_seen().await, 1);

        server.sql("UPDATE login_sessions SET revoked_at=1").await;
        assert!(matches!(server.drafts().await, Err(Error::Rpc(-32016, _))));
        assert!(*server.peer.close.borrow() == Status::Revoked);
        assert!(matches!(server.drafts().await, Err(Error::Rpc(-32001, _))));
    }

    proptest! {
        #[test]
        fn connection_index_survives_disconnect_and_id_reuse(
            changes in prop::collection::vec((1..12u64, 0..6i64), 1..64)
        ) {
            let mut peers = Peers::default();
            let mut expected = HashMap::new();
            for (id, user) in changes {
                if user == 0 {
                    peers.remove(id);
                    expected.remove(&id);
                } else {
                    let (events, _) = mpsc::channel(1);
                    peers.insert(
                        id,
                        Peer {
                            login: Login {
                                user,
                                id: id as i64,
                                expires: 0,
                                username: String::new(),
                                device: String::new(),
                                seen: Default::default(),
                            },
                            events,
                            close: watch::channel(Status::Connected).0,
                        },
                    );
                    expected.insert(id, user);
                }
                for account in 1..6 {
                    let mut ids = peers
                        .for_user(account)
                        .map(|(key, _)| key)
                        .collect::<Vec<_>>();
                    let mut target = expected
                        .iter()
                        .filter_map(|(&key, &owner)| (owner == account).then_some(key))
                        .collect::<Vec<_>>();
                    ids.sort_unstable();
                    target.sort_unstable();
                    prop_assert_eq!(ids, target);
                }
            }
        }
    }
}
