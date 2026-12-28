use crate::{Error, RpcResult, account, avatar, contacts, conversations, messages, now};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::sync::{mpsc, watch};

pub struct Login {
    pub user: i64,
    pub id: i64,
    pub expires: i64,
    pub username: String,
    pub device: String,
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
}

#[derive(Default)]
pub(crate) struct Peers {
    connections: HashMap<u64, Peer>,
    by_user: HashMap<i64, Vec<u64>>,
}

impl Peers {
    pub fn insert(&mut self, id: u64, peer: Peer) {
        self.remove(id);
        self.by_user.entry(peer.login.user).or_default().push(id);
        self.connections.insert(id, peer);
    }

    fn remove(&mut self, id: u64) -> Option<Peer> {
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
            .map(|id| (*id, &self.connections[id]))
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
            let device = peer.login.device;
            if !device.is_empty()
                && !self
                    .peers
                    .for_user(user)
                    .any(|(_, p)| p.login.device == device)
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
            .ok_or(Error::Rpc(-32001, "Authentication required"))?;
        let login = &peer.login;
        let db = self.db.transaction()?;
        let time = now();
        if !db
            .prepare_cached(
                "SELECT 1 FROM login_sessions WHERE id=? AND revoked_at IS NULL AND created_at>?",
            )?
            .exists([login.id, time - account::LIFETIME])?
        {
            peer.close.send_replace(Status::Revoked);
            return Err(account::EXPIRED);
        }
        db.prepare_cached(
            "UPDATE login_sessions SET last_seen=?1 WHERE id=?2 AND last_seen<=?1-60000",
        )?
        .execute([time, login.id])?;
        let mut ctx = Context {
            db: &db,
            user: login.user,
            login: login.id,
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

pub struct Context<'a> {
    pub db: &'a Connection,
    pub user: i64,
    pub login: i64,
    pub username: &'a str,
    pub device: &'a str,
    pub id: u64,
    peers: &'a Peers,
    events: Vec<Event>,
    pub revoked: Vec<i64>,
    pub avatars: &'a mut HashMap<u64, avatar::Upload>,
    pub invite_attempts: &'a mut conversations::InviteAttempts,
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
pub type Handler = fn(&mut Context<'_>, &str, &Value) -> RpcResult;
pub fn route(method: &str) -> Result<Handler, Error> {
    Ok(match method {
        "list_login_sessions"
        | "revoke_login_session"
        | "revoke_other_login_sessions"
        | "logout_session" => account::handle,
        "send_friend_request"
        | "respond_friend_request"
        | "get_friend_requests"
        | "remove_contact"
        | "get_user_profile"
        | "set_user_profile"
        | "set_friend_remark"
        | "move_friend"
        | "create_friend_group"
        | "rename_friend_group"
        | "delete_friend_group"
        | "get_contacts"
        | "block_user"
        | "unblock_user"
        | "list_blocked_users"
        | "get_presence"
        | "search_users" => contacts::handle,
        "begin_avatar_upload"
        | "upload_avatar_chunk"
        | "finish_avatar_upload"
        | "cancel_avatar_upload"
        | "get_avatar"
        | "clear_avatar" => avatar::handle,
        "edit_message"
        | "delete_message"
        | "set_message_reaction"
        | "set_message_bookmark"
        | "get_message_bookmark"
        | "list_message_bookmarks"
        | "get_poll"
        | "vote_poll"
        | "close_poll"
        | "get_poll_voters"
        | "get_forwarded_messages"
        | "get_messages"
        | "search_messages"
        | "search_all_messages"
        | "message_search_scopes"
        | "send_message" => messages::handle,
        "create_channel"
        | "list_channels"
        | "subscribe_channel"
        | "unsubscribe_channel"
        | "delete_channel" => conversations::channels::handle,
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
        | "get_members"
        | "get_group_invite"
        | "create_group_invite"
        | "revoke_group_invite"
        | "join_group"
        | "set_group_join_approval"
        | "get_group_join_requests"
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
        | "get_conversations"
        | "set_draft"
        | "get_drafts"
        | "mark_read"
        | "set_typing" => conversations::handle,
        _ => return Err(Error::NotFound),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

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
