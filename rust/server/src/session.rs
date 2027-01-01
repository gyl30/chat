use crate::{
    Database, Error, RpcResult, account, attachments, avatar, contacts, conversations, messages,
    now,
};
use axum::extract::ws::Utf8Bytes;
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering::Relaxed},
    },
};
use tokio::sync::{mpsc, oneshot, watch};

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
    pub events: mpsc::Sender<Utf8Bytes>,
    pub close: watch::Sender<Status>,
}

/// 通知只序列化一次，所有接收者共用同一份文本。
pub fn event(method: &str, params: Value) -> Utf8Bytes {
    chat_protocol::notification(method, params)
        .to_string()
        .into()
}

impl Peer {
    pub fn send(&self, event: &Utf8Bytes) {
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

    /// 登录仍有效时返回数据库中的最近活动时间，否则返回 EXPIRED。
    fn verify(&self, db: &Connection, time: i64) -> Result<i64, Error> {
        db.prepare_cached(
            "SELECT last_seen FROM login_sessions WHERE id=? AND revoked_at IS NULL AND created_at>?",
        )?
        .query_row([self.login.id, time - account::LIFETIME], |r| r.get(0))
        .optional()?
        .ok_or(account::EXPIRED)
    }

    /// 只能根据已经提交的结果断开失效的登录。
    fn settle<T>(&self, result: Result<T, Error>) -> Result<T, Error> {
        if matches!(&result, Err(error) if *error == account::EXPIRED) {
            self.close.send_replace(Status::Revoked);
        }
        result
    }
}

pub async fn read<T: Send + 'static>(
    db: &Database,
    id: u64,
    peer: &Arc<Peer>,
    work: impl FnOnce(&View<'_>) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    if peer.login.seen.load(Relaxed) <= now() - ACTIVITY_INTERVAL {
        db.write(id, |_| Ok(())).await?;
    }
    let peer = peer.clone();
    db.read(move |db| {
        if !peer.active() {
            return Err(UNAUTHENTICATED);
        }
        let snapshot = db.transaction()?;
        peer.settle(peer.verify(&snapshot, now()))?;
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

    fn active(&self, id: u64) -> Result<&Arc<Peer>, Error> {
        self.connections
            .get(&id)
            .filter(|peer| peer.active())
            .ok_or(UNAUTHENTICATED)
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
    memory: Memory,
}

/// 不随数据库回滚的状态，改动它的请求不能与其他写请求合并提交。
#[derive(Default)]
pub struct Memory {
    pub avatars: HashMap<u64, avatar::Upload>,
    pub invites: conversations::InviteAttempts,
}

impl State {
    pub fn new(db: Connection) -> Self {
        Self {
            db,
            peers: Peers::default(),
            memory: Memory::default(),
        }
    }

    pub fn disconnect(&mut self, id: u64) -> Result<(), Error> {
        self.memory.avatars.remove(&id);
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
        let event = event("presence", json!({"user":user,"online":online}));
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
        work: impl FnOnce(&mut Context<'_>, &mut Memory) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let peer = self.peers.active(id)?;
        let db = self.db.transaction()?;
        let result = attempt(&db, &self.peers, id, |ctx| work(ctx, &mut self.memory));
        let (value, effects) = peer.settle(result)?;
        db.commit()?;
        effects.publish(&self.peers, id);
        Ok(value)
    }

    /// 在一个事务中依次执行已经排队的写请求，提交成功后才发出回复和通知。
    /// 返回取出后不能合并的任务。
    pub fn batch<J>(
        &mut self,
        first: Write,
        mut next: impl FnMut() -> Option<Result<Write, J>>,
    ) -> rusqlite::Result<Option<J>> {
        const LIMIT: usize = 64;
        let mut db = self.db.transaction()?;
        let mut settled = vec![first(&mut db, &self.peers)];
        let mut left = None;
        // SQLite 遇到磁盘写满等错误会自行回滚整个事务，之后不能再执行别的请求。
        while !db.is_autocommit() && settled.len() < LIMIT {
            match next() {
                Some(Ok(work)) => settled.push(work(&mut db, &self.peers)),
                Some(Err(job)) => {
                    left = Some(job);
                    break;
                }
                None => break,
            }
        }
        match db.commit() {
            Ok(()) => {
                for settle in settled {
                    settle(&self.peers);
                }
            }
            // 丢弃尚未发出的回复，等待者会收到服务器错误。
            Err(error) => eprintln!("SQLite: {error}"),
        }
        Ok(left)
    }
}

type Settle = Box<dyn FnOnce(&Peers)>;
pub type Write = Box<dyn FnOnce(&mut Transaction<'_>, &Peers) -> Settle + Send>;

pub fn write<T: Send + 'static>(
    id: u64,
    work: impl FnOnce(&mut Context<'_>) -> Result<T, Error> + Send + 'static,
    reply: oneshot::Sender<Result<T, Error>>,
) -> Write {
    Box::new(move |db, peers| {
        if reply.is_closed() {
            return Box::new(|_| {});
        }
        let result = (|| {
            let point = db.savepoint()?;
            let done = attempt(&point, peers, id, work)?;
            point.commit()?;
            Ok(done)
        })();
        Box::new(move |peers| {
            let result = match peers.connections.get(&id) {
                Some(peer) => peer.settle(result),
                None => result,
            };
            let _ = reply.send(result.map(|(value, effects)| {
                effects.publish(peers, id);
                value
            }));
        })
    })
}

/// 提交之后才能生效的内容。
struct Effects {
    seen: i64,
    events: Vec<Event>,
    revoked: Vec<i64>,
}

impl Effects {
    fn publish(self, peers: &Peers, id: u64) {
        let Self {
            seen,
            events,
            revoked,
        } = self;
        if let Some(peer) = peers.connections.get(&id) {
            peer.login.seen.store(seen, Relaxed);
        }
        if !revoked.is_empty() {
            for (&key, peer) in &peers.connections {
                if key != id && revoked.contains(&peer.login.id) {
                    peer.close.send_replace(Status::Revoked);
                }
            }
        }
        for event in events {
            for (key, peer) in peers.for_user(event.user) {
                if (event.include_sender || key != id) && !revoked.contains(&peer.login.id) {
                    peer.send(&event.text);
                }
            }
        }
    }
}

fn attempt<T>(
    db: &Connection,
    peers: &Peers,
    id: u64,
    work: impl FnOnce(&mut Context<'_>) -> Result<T, Error>,
) -> Result<(T, Effects), Error> {
    let peer = peers.active(id)?;
    let login = &peer.login;
    let time = now();
    let seen = Login::touch(db, login.id, peer.verify(db, time)?, time)?;
    let mut ctx = Context {
        view: View {
            db,
            user: login.user,
            login: login.id,
        },
        device: &login.device,
        username: &login.username,
        id,
        peers,
        events: vec![],
        revoked: vec![],
    };
    let value = work(&mut ctx)?;
    Ok((
        value,
        Effects {
            seen,
            events: ctx.events,
            revoked: ctx.revoked,
        },
    ))
}

struct Event {
    user: i64,
    include_sender: bool,
    text: Utf8Bytes,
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
}

impl<'a> Deref for Context<'a> {
    type Target = View<'a>;

    fn deref(&self) -> &View<'a> {
        &self.view
    }
}

impl Context<'_> {
    pub fn send(&mut self, user: i64, include_sender: bool, text: Utf8Bytes) {
        self.events.push(Event {
            user,
            include_sender,
            text,
        });
    }
    pub fn notify(&mut self, users: impl IntoIterator<Item = i64>, method: &str, params: Value) {
        let text = event(method, params);
        for user in users {
            self.send(user, false, text.clone());
        }
    }
    pub fn notify_all(
        &mut self,
        users: impl IntoIterator<Item = i64>,
        method: &str,
        params: Value,
    ) {
        let text = event(method, params);
        for user in users {
            self.send(user, true, text.clone());
        }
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
    pub fn changed(&mut self, conversation: i64) -> Result<(), Error> {
        self.notify(
            self.members(conversation)?,
            "conversation",
            json!({"conversation":conversation}),
        );
        Ok(())
    }
}

/// 只读函数在读线程的快照上执行，其余函数在唯一的写线程上执行。
/// 排队的 Write 会合并提交，Alone 总是单独提交。
pub enum Handler {
    Read(fn(&View<'_>, &str, &Value) -> RpcResult),
    Write(fn(&mut Context<'_>, &str, &Value) -> RpcResult),
    Alone(fn(&mut Context<'_>, &mut Memory, &str, &Value) -> RpcResult),
}

pub fn route(method: &str) -> Result<Handler, Error> {
    use Handler::{Alone, Read, Write};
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
        | "clear_avatar" => Alone(avatar::handle),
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
        "create_publish_key" | "list_publish_keys" | "revoke_publish_key" => {
            Write(crate::publishing::keys::handle)
        }
        "list_bots" | "list_bot_bindings" | "agent_inbox" => Read(crate::publishing::bots::list),
        "create_bot" | "update_bot" | "delete_bot" | "set_bot_binding" | "remove_bot_binding"
        | "rotate_bot_token" | "revoke_bot_token" => Write(crate::publishing::bots::handle),
        "list_channels" => Read(conversations::channels::list),
        "create_channel" | "subscribe_channel" | "unsubscribe_channel" | "delete_channel" => {
            Write(conversations::channels::handle)
        }
        "get_members" | "get_group_invite" | "get_group_join_requests" | "get_drafts" => {
            Read(conversations::read)
        }
        "sync" => Read(conversations::sync),
        "join_group" => Alone(conversations::join),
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
        | "group_governance"
        | "create_group_invite"
        | "revoke_group_invite"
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
        Handler::Read(handler) => state.transaction(client, |ctx, _| {
            ctx.db.pragma_update(None, "query_only", true)?;
            let result = handler(ctx, method, params);
            ctx.db.pragma_update(None, "query_only", false)?;
            result
        }),
        Handler::Write(handler) => state.transaction(client, |ctx, _| handler(ctx, method, params)),
        Handler::Alone(handler) => {
            state.transaction(client, |ctx, memory| handler(ctx, memory, method, params))
        }
    }
}

impl State {
    pub(crate) fn publish_as<T>(
        &mut self,
        publisher: &crate::publishing::keys::Publisher,
        work: impl FnOnce(&mut Context<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let db = self.db.transaction()?;
        publisher.verify(&db)?;
        let mut ctx = Context {
            view: View {
                db: &db,
                user: publisher.user,
                login: 0,
            },
            username: &publisher.username,
            device: "channel-publish",
            id: 0,
            peers: &self.peers,
            events: vec![],
            revoked: vec![],
        };
        let value = work(&mut ctx)?;
        let effects = Effects {
            seen: 0,
            events: ctx.events,
            revoked: ctx.revoked,
        };
        db.commit()?;
        effects.publish(&self.peers, 0);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    struct Server {
        db: Database,
        peer: Arc<Peer>,
        inbox: Arc<std::sync::Mutex<mpsc::Receiver<Utf8Bytes>>>,
        files: tempfile::TempDir,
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
            events: events.clone(),
            close: watch::channel(Status::Connected).0,
        });
        let other = Peer {
            login: Login {
                user: 2,
                id: 2,
                expires: now() + 300_000,
                username: "b".into(),
                device: String::new(),
                seen: now().into(),
            },
            events,
            close: watch::channel(Status::Connected).0,
        };
        let connected = peer.clone();
        db.run(move |s| {
            s.db.execute_batch(
                "INSERT INTO users(username,password_hash) VALUES('a',printf('%060d',1)),('b',printf('%060d',2));
                INSERT INTO login_sessions(user_id,token_hash,installation,device_name,client_type,created_at,last_seen)
                    SELECT id,printf('%064d',id),'','test','test',unixepoch()*1000,unixepoch()*1000 FROM users;
                INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group','test',NULL,1);
                INSERT INTO conversation_members(conversation_id,user_id) VALUES(1,1),(1,2);",
            )?;
            s.peers.insert(1, connected);
            s.peers.insert(2, other);
            Ok(())
        })
        .await
        .unwrap();
        Server {
            db,
            peer,
            inbox: Arc::new(std::sync::Mutex::new(inbox)),
            files,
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

    #[tokio::test]
    async fn bot_poll_checks_revoke_again_before_returning_new_owner_messages() {
        use axum::{
            body::Body,
            extract::{Path, Request},
            http::StatusCode,
            response::IntoResponse,
        };
        let server = server().await;
        let db = &server.db;
        let created = db
            .run(|s| call(s, 1, "create_bot", &json!({"name":"测试"})))
            .await
            .unwrap();
        let bot = created["bot"]["id"].as_i64().unwrap();
        let conversation = created["bot"]["conversation"].as_i64().unwrap();
        let poll = |query: &str| {
            let req = Request::get(format!("/api/v1/bot/getUpdates?{query}"))
                .header(
                    "Authorization",
                    format!("Bearer {}", created["token"].as_str().unwrap()),
                )
                .body(Body::empty())
                .unwrap();
            crate::publishing::bot_api::request(db.clone(), Path("getUpdates".to_owned()), req)
        };
        for query in ["timeout=31", "offset=-1", "offset=1&offset=2"] {
            assert_eq!(
                poll(query).await.into_response().status(),
                StatusCode::BAD_REQUEST
            );
        }
        assert_eq!(
            poll("offset=0").await.unwrap().0,
            json!({"ok":true,"updates":[]})
        );
        let mut pending = std::pin::pin!(poll("timeout=5"));
        tokio::select! {
            result = &mut pending => panic!("empty poll returned early: {result:?}"),
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
        db.run(move |s| {
            call(s, 1, "rotate_bot_token", &json!({"bot_id":bot}))?;
            call(
                s,
                1,
                "send_message",
                &json!({"conversation":conversation,"text":"新消息","client_id":1}),
            )
        })
        .await
        .unwrap();
        assert_eq!(
            pending.await.into_response().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    type Work = Box<dyn FnOnce(&mut Context<'_>) -> RpcResult + Send>;

    fn send(id: i64) -> Work {
        Box::new(move |ctx| {
            let message = json!({"conversation":1,"text":format!("第{id}条"),"client_id":id});
            messages::handle(ctx, "send_message", &message)
        })
    }

    impl Server {
        /// 写线程忙时排好全部请求，使它们进入同一批。
        async fn together(&self, works: Vec<Work>) -> Vec<RpcResult> {
            let (release, held) = std::sync::mpsc::channel::<()>();
            let busy = self.db.run(move |_| {
                let _ = held.recv();
                Ok(())
            });
            let requests = futures_util::future::join_all(
                works.into_iter().map(|work| self.db.write(1, work)),
            );
            let queued = async { drop(release) };
            let (_, results, ()) = tokio::join!(busy, requests, queued);
            results
        }

        fn events(&self) -> Vec<i64> {
            let mut inbox = self.inbox.lock().unwrap();
            std::iter::from_fn(|| inbox.try_recv().ok())
                .map(|text| serde_json::from_str::<Value>(&text).unwrap())
                .map(|event| event["params"]["id"].as_i64().unwrap())
                .collect()
        }

        /// 另一个连接看到的内容，即已经提交的内容。
        fn committed(&self) -> impl Fn() -> Vec<i64> + Send + use<> {
            let path = self.files.path().join("chat.sqlite");
            move || {
                Connection::open(&path)
                    .unwrap()
                    .prepare("SELECT client_id FROM messages ORDER BY id")
                    .unwrap()
                    .query_map([], |r| r.get(0))
                    .unwrap()
                    .collect::<rusqlite::Result<_>>()
                    .unwrap()
            }
        }
    }

    #[tokio::test]
    async fn queued_writes_share_a_commit_and_a_failed_one_leaves_no_trace() {
        let server = server().await;
        let (committed, inbox) = (server.committed(), server.inbox.clone());
        let failing: Work = Box::new(move |ctx| {
            send(2)(ctx)?;
            assert!(committed().is_empty());
            assert!(inbox.lock().unwrap().is_empty(), "提交之前不能发出通知");
            Err(Error::Invalid)
        });
        let results = server.together(vec![send(1), failing, send(3)]).await;
        assert_eq!(results[0].as_ref().unwrap()["client_id"], 1);
        assert_eq!(results[1], Err(Error::Invalid));
        assert_eq!(results[2].as_ref().unwrap()["client_id"], 3);
        assert_eq!(server.committed()(), [1, 3]);
        let ids = [&results[0], &results[2]].map(|r| r.as_ref().unwrap()["id"].as_i64().unwrap());
        assert_eq!(server.events(), ids);
    }

    #[tokio::test]
    async fn a_failed_commit_fails_the_whole_batch_without_events() {
        let server = server().await;
        // 群主不是成员，违反推迟到提交时才检查的外键。
        let poison: Work = Box::new(|ctx| {
            ctx.db.execute(
                "INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group','x',1,1)",
                [],
            )?;
            Ok(Value::Null)
        });
        let revoke: Work = Box::new(|ctx| {
            account::handle(ctx, "revoke_other_login_sessions", &json!({}))?;
            ctx.revoked.push(2);
            Ok(Value::Null)
        });
        let results = server
            .together(vec![send(1), revoke, poison, send(2)])
            .await;
        assert!(results.iter().all(|r| *r == Err(Error::Server)));
        assert!(server.committed()().is_empty());
        assert!(server.events().is_empty());

        assert!(server.together(vec![send(1)]).await[0].is_ok());
        assert_eq!(server.committed()(), [1]);
        assert_eq!(server.events().len(), 1, "提交失败时不能断开其他登录");
    }

    #[tokio::test]
    async fn a_lost_transaction_ends_the_batch_before_later_writes() {
        let server = server().await;
        // SQLite 遇到磁盘写满等错误时同样会回滚整个事务。
        let lost: Work = Box::new(|ctx| {
            ctx.db.execute_batch("ROLLBACK")?;
            Ok(Value::Null)
        });
        let results = server.together(vec![send(1), lost, send(2)]).await;
        assert_eq!(results[0], Err(Error::Server));
        assert_eq!(results[1], Err(Error::Server));
        assert!(results[2].is_ok());
        assert_eq!(server.committed()(), [2]);
        assert_eq!(server.events().len(), 1);
    }

    #[tokio::test]
    async fn a_login_revoked_in_a_failed_batch_stays_connected() {
        let server = server().await;
        let revoked: Work = Box::new(|ctx| {
            ctx.db.execute_batch(
                "UPDATE login_sessions SET revoked_at=1 WHERE id=1;
                INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group','x',1,1);",
            )?;
            Ok(Value::Null)
        });
        let results = server.together(vec![revoked, send(1)]).await;
        assert!(results.iter().all(|r| *r == Err(Error::Server)));
        assert!(*server.peer.close.borrow() == Status::Connected);
        assert!(server.together(vec![send(1)]).await[0].is_ok());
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
