use super::*;
use chat_client::{
    channel::ChannelLookup,
    conversations::{self, ListUpdate},
};

impl Chat {
    pub(super) fn event(&mut self, event: Event) {
        self.notification_event(&event);
        if let Some(session) = &self.session {
            session.pictures.observe(&event);
        }
        match event {
            Event::Restored(user) => {
                self.enter(user);
                self.state.notice = "正在连接…".into();
            }
            Event::Syncing => self.synced = false,
            Event::Conversations(update) => self.list_changed(update),
            Event::Conversation(room) => self.room_changed(room),
            Event::StoredPage {
                conversation,
                result,
            } => self.show_stored(conversation, &result),
            Event::Online(user) => {
                self.enter(user);
                self.state.online = true;
                self.state.notice.clear();
                self.invalidate_search();
                self.call("list_blocked_users", json!({}));
                self.call("get_drafts", json!({}));
                self.call("get_presence", json!({}));
                self.call("get_contacts", json!({}));
                self.dispatch(Action::Discover {
                    query: self.query.clone(),
                });
                if self.state.active > 0 {
                    self.refresh_members();
                    self.open(self.state.active);
                }
            }
            Event::LoggedOut(reason) => {
                let mut next = Self::at(std::mem::take(&mut self.state.server));
                if self.remember_login {
                    next = next.with_login_history();
                }
                next.desktop = std::mem::take(&mut self.desktop);
                next.state.username = std::mem::take(&mut self.state.username);
                next.state.notice = reason;
                next.state.tools.generation = self.state.tools.generation.wrapping_add(1);
                *self = next;
            }
            Event::Offline => {
                self.suspend_tools();
                self.seen = 0;
                self.page_changes = Default::default();
                self.reading.disconnected();
                self.pictures.disconnected();
                self.creating = false;
                self.synced = false;
                self.state.online = false;
                self.invalidate_search();
                self.typing.clear();
                self.presence.clear();
                self.sync_presence();
                self.state.notice = "连接中断，正在重连".into();
            }
            Event::Error(reason) => self.state.notice = reason,
            Event::CallFailed { method, reason } => {
                match method {
                    "set_typing" => return,
                    "get_messages" => {
                        self.state.loading = false;
                        self.page_changes.finish_failed();
                        if self.retry_without_anchor() {
                            return;
                        }
                    }
                    "mark_read" => self.seen = 0,
                    "create_channel" => self.creating = false,
                    _ => {}
                }
                self.state.notice = reason;
            }
            Event::Draft(draft) => self.receive_draft(draft),
            Event::DraftAdjusted { submitted, draft } => {
                self.receive_adjusted_draft(submitted, draft);
            }
            Event::QueueFailed(draft, reason) => {
                self.restore_failed(draft);
                self.state.notice = reason;
            }
            Event::Uploads(uploads) => self.uploads = uploads,
            Event::Outbox(pending) => {
                // 失败消息会一直留在发件箱，只提示这次由待发送变为失败的消息。
                let failed = pending.iter().find_map(|item| {
                    let reason = item.failure()?;
                    let previous = self.outbox.iter().find(|old| old.id == item.id)?;
                    previous.failure().is_none().then_some(reason)
                });
                if let Some(reason) = failed {
                    self.state.notice = format!("发送失败：{reason}");
                }
                self.outbox = pending;
                let previous = std::mem::take(&mut self.state.sending);
                self.sync_sending();
                let queued = |m: &Message| !previous.iter().any(|old| old.id == m.id);
                if !self.state.more_newer && self.state.sending.iter().any(queued) {
                    self.scroll_to_end();
                }
                self.refresh_queue(true);
            }
            Event::Notification(method, v) => {
                let active = v["conversation"] == self.state.active;
                match method.as_str() {
                    "login_sessions_changed" => self.login_sessions_changed(),
                    "typing" if active && self.state.online => {
                        self.typing
                            .observe(&v, self.state.active, self.state.user, Instant::now());
                        self.sync_subtitle();
                    }
                    "presence" => {
                        self.presence.update(&v);
                        self.typing.update_presence(&v);
                        self.sync_presence();
                    }
                    "contacts_changed" | "friendship" | "blocks_changed" => {
                        if method == "blocks_changed" {
                            self.call("list_blocked_users", json!({}));
                        }
                        self.call("get_presence", json!({}));
                        self.call("get_contacts", json!({}));
                    }
                    "draft_changed" => {
                        if let Ok(draft) = serde_json::from_value(v) {
                            self.receive_draft(draft);
                        }
                    }
                    // 本账号的阅读位置只影响会话列表。
                    "read" if v["user"] == self.state.user => {}
                    "read" if active => {
                        if let Some(range) = self.receipts.observe(&v, self.state.user) {
                            let rows = &mut self.state.messages;
                            let start = rows.partition_point(|m| m.id < *range.start());
                            for row in rows[start..]
                                .iter_mut()
                                .take_while(|m| m.id <= *range.end())
                            {
                                if row.receipt.is_some() {
                                    row.receipt = Some(Receipt::Read);
                                }
                            }
                        }
                    }
                    "message" => self.incoming(&v),
                    "reaction" | "poll_updated" => {
                        if let (Some(room), Some(id)) =
                            (v["conversation"].as_i64(), v["message"].as_i64())
                        {
                            self.update_activity(room, id, &v);
                        }
                    }
                    "message_updated" => {
                        if let Some(room) = v["conversation"].as_i64() {
                            self.search_changed(room, v["id"].as_i64());
                            if !active {
                                self.reading.drop_snapshot(room);
                            }
                        }
                        if active && let Some(id) = v["id"].as_i64() {
                            self.page_changes.record(&v);
                            let rows = &mut self.state.messages;
                            if let Ok(i) = rows.binary_search_by_key(&id, |m| m.id) {
                                rows[i].apply_update(&v);
                                Message::group(rows, i, i + 2);
                                self.adjust_unread();
                            }
                            if v["deleted"] == true {
                                self.pictures.forget(id);
                                self.state.selected.retain(|&mid| mid != id);
                                for row in &mut self.state.messages {
                                    if row.reply_to == id {
                                        row.reply_to = 0;
                                    }
                                }
                            }
                        }
                    }
                    "conversation" | "conversation_view" => {
                        if v["removed"] == true {
                            if let Some(id) = v["conversation"].as_i64() {
                                self.remove(id);
                                self.refresh_removed_channel(id);
                            }
                        } else if v["action"] == "clear" {
                            if let Some(id) = v["conversation"].as_i64() {
                                self.search_changed(id, None);
                                self.reading.forget(id);
                            }
                            if active {
                                self.state.messages.clear();
                                self.reset_reading();
                                self.open(self.state.active);
                            }
                        } else if active && matches!(v["action"].as_str(), Some("hide" | "hidden"))
                        {
                            self.set_active(0);
                        } else if active && method == "conversation" {
                            self.refresh_members();
                        }
                    }
                    _ => {}
                }
            }
            Event::Reply {
                method,
                params,
                result,
            } => self.reply(method, params, result),
            _ => {}
        }
    }

    pub(super) fn sync_sending(&mut self) {
        self.state.sending = self
            .outbox
            .iter()
            .filter(|item| item.params["conversation"] == self.state.active)
            .filter_map(|item| Message::pending(item, self.state.user))
            .collect();
    }

    fn sync_blocks(&mut self) {
        for room in &mut self.state.rooms {
            if let Readers::Direct(peer) = room.readers {
                room.posting = if self.blocked.contains(&peer) {
                    Posting::Blocked
                } else {
                    Posting::Allowed
                };
            }
        }
    }

    fn sync_presence(&mut self) {
        for room in &mut self.state.rooms {
            if let Readers::Direct(peer) = room.readers {
                let online = self.presence.is_online(peer);
                if room.peer_online != online {
                    room.peer_online = online;
                    room.subtitle = if online {
                        "在线".into()
                    } else {
                        String::new()
                    };
                }
            }
        }
        self.sync_subtitle();
        self.refresh_sidebar();
    }

    pub(crate) fn update_activity(&mut self, room: i64, id: i64, value: &Value) {
        let activity = Activity::parse(value, self.state.user);
        if room == self.state.active {
            self.reading.record_activity(id, &activity);
            let rows = &mut self.state.messages;
            if let Ok(i) = rows.binary_search_by_key(&id, |m| m.id) {
                rows[i].merge_activity(&activity);
            }
        }
        self.refresh_message_tools(room, id, &activity);
    }

    pub(super) fn resolve_message(&self, v: &Value) -> Option<Message> {
        let mut message = Message::parse(v, self.state.user)?;
        if let Some(change) = self.page_changes.get(message.id) {
            message.apply_update(change);
        }
        let rows = &self.state.messages;
        if let Ok(i) = rows.binary_search_by_key(&message.id, |m| m.id) {
            if rows[i].revision > message.revision {
                let mut current = rows[i].clone();
                current.merge_activity(&message.interactions);
                message = current;
            } else {
                message.merge_activity(&rows[i].interactions);
            }
        }
        if let Some(activity) = self.reading.activity.get(&message.id) {
            message.merge_activity(activity);
        }
        Some(message)
    }

    pub(super) fn incoming(&mut self, v: &Value) {
        if v["conversation"] == self.state.active
            && let Some(mut msg) = self.resolve_message(v)
        {
            if self.defer_new_message(&msg) {
                return;
            }
            msg.update_receipt(&self.receipts);
            let rows = &mut self.state.messages;
            let i = match rows.binary_search_by_key(&msg.id, |m| m.id) {
                Ok(i) => {
                    rows[i] = msg;
                    i
                }
                Err(i) => {
                    rows.insert(i, msg);
                    i
                }
            };
            Message::group(rows, i, i + 2);
            self.trim_messages();
        }
    }

    fn enter(&mut self, user: i64) {
        if self.remember_login && self.state.connecting && self.session.is_some() {
            chat_ui_media::preferences::remember_login(&self.state.username, &self.state.server);
            self.state.recent_accounts.clear();
        }
        self.state.connecting = false;
        self.state.user = user;
        self.restore_folders();
    }

    fn remove(&mut self, id: i64) {
        self.search_room_removed(id);
        self.drafts.remove(id);
        self.reading.forget(id);
        self.conversations.retain(|c| c["id"] != id);
        self.state.rooms.retain(|r| r.id != id);
        self.refresh_sidebar();
        if self.state.active == id {
            self.set_active(0);
        }
    }

    fn reply(&mut self, method: &str, p: Value, r: Value) {
        let active = p["conversation"] == self.state.active;
        match method {
            "get_presence" => {
                self.presence.replace(&r);
                self.typing.update_presence(&r);
                self.sync_presence();
            }
            "list_blocked_users" => {
                self.blocked = r["users"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|user| user["id"].as_i64())
                    .collect();
                self.sync_blocks();
                self.sync_room();
            }
            "get_contacts" => self.update_contacts(&r),
            "open_direct_conversation" => {
                if let Some(room) = r["conversation"].as_i64() {
                    self.select_room(room);
                }
            }
            "get_members" if active && self.receipts.readers() == Readers::Group => {
                if let Some(members) = r["members"].as_array() {
                    self.receipts.replace_members(members);
                    self.sync_receipts();
                    self.typing.retain_members(members);
                    self.sync_subtitle();
                }
            }
            "get_messages" => self.receive_page(&p, &r),
            "send_message" => {
                self.incoming(&r);
                if active && r["hidden"] != true {
                    self.latest();
                }
            }
            "list_channels" => self.channel_page(&p, r),
            "create_channel" | "subscribe_channel" | "delete_channel" | "unsubscribe_channel" => {
                if method == "create_channel" {
                    self.creating = false;
                }
                let Some(id) = r["conversation"]
                    .as_i64()
                    .or_else(|| p["conversation"].as_i64())
                else {
                    return;
                };
                if matches!(method, "create_channel" | "subscribe_channel") {
                    self.open(id);
                } else {
                    self.remove(id);
                }
                if method == "create_channel" {
                    self.dispatch(Action::Discover {
                        query: self.query.clone(),
                    });
                } else if method == "delete_channel" {
                    self.state.channels.retain(|c| c.id != id);
                } else if method == "unsubscribe_channel" && r["changed"] == false {
                    self.refresh_removed_channel(id);
                }
            }
            _ => {}
        }
    }

    // 退订和删除共用 removed 通知，需要重新核对目录。
    fn refresh_removed_channel(&mut self, id: i64) {
        if self.state.channels.iter().any(|c| c.id == id) {
            self.call("list_channels", ChannelLookup(id).params());
        }
    }

    fn channel_page(&mut self, params: &Value, result: Value) {
        let before = params["before"].as_i64();
        let lookup = ChannelLookup::from_params(params);
        if lookup.is_none() && (params["query"] != self.query || before.unwrap_or(0) != self.cursor)
        {
            return;
        }
        let Ok(page) = serde_json::from_value::<ChannelPage>(result) else {
            self.error("频道列表格式无效");
            return;
        };
        if let Some(lookup) = lookup {
            lookup.apply(page, &mut self.state.channels, |c| c.id);
            return;
        }
        if self.cursor == 0 {
            self.state.channels.clear();
        }
        self.state
            .channels
            .extend(page.channels.into_iter().map(Channel::from));
        self.cursor = page.next;
        self.state.more_channels = self.cursor > 0;
    }

    /// 收发消息或已读后的一个会话，只有摘要、未读数和位置会变。
    fn room_changed(&mut self, entry: Value) {
        let (from, to) = conversations::upsert(&mut self.conversations, entry);
        let entry = &self.conversations[to];
        let mut room = match from {
            Some(from) => self.state.rooms.remove(from),
            None => Room::parse(entry).unwrap_or_default(),
        };
        room.sync_activity(entry);
        room.filter(&self.room_filter);
        self.state.rooms.insert(to, room);
        self.refresh_sidebar();
    }

    pub(super) fn list_changed(&mut self, mut update: ListUpdate) {
        update.conversations.retain(|entry| entry["id"].is_i64());
        let rooms: Vec<Room> = update
            .conversations
            .iter()
            .filter_map(Room::parse)
            .collect();
        for (room, entry) in rooms.iter().zip(&update.conversations) {
            if room.channel
                && let Some(members) = entry["member_count"].as_i64()
                && let Ok(index) = self.state.channels.binary_search_by(|c| room.id.cmp(&c.id))
            {
                let channel = &mut self.state.channels[index];
                channel.subscribed = true;
                // 会话人数包括所有者，目录只统计订阅者。
                let count = members.max(1) - 1;
                if count != channel.count {
                    channel.set_count(count);
                }
            }
        }
        if update.replace {
            self.conversations = update.conversations;
            self.state.rooms = rooms;
        } else {
            for id in update.removed {
                self.conversations.retain(|c| c["id"] != id);
                self.state.rooms.retain(|r| r.id != id);
            }
            for (entry, room) in update.conversations.into_iter().zip(rooms) {
                let (from, to) = conversations::upsert(&mut self.conversations, entry);
                if let Some(from) = from {
                    self.state.rooms.remove(from);
                }
                self.state.rooms.insert(to, room);
            }
        }
        self.folders = update
            .folders
            .iter()
            .filter_map(|f| Some((f["id"].as_i64()?, f["name"].as_str()?.to_owned())))
            .collect();
        self.synced = update.settled;
        self.sync_blocks();
        self.prune_pictures();
        self.flush_notifications();
        for room in &mut self.state.rooms {
            room.filter(&self.room_filter);
        }
        self.sync_presence();
        let active = self.state.active;
        if self.state.rooms.iter().any(|r| r.id == active) || !self.synced {
            self.sync_room();
        } else {
            self.set_active(0);
        }
        if self.synced {
            self.restore_tools();
        }
    }
}

#[cfg(test)]
impl Chat {
    pub(crate) fn listed(&mut self, page: &Value) {
        let rows = |key: &str| page[key].as_array().cloned().unwrap_or_default();
        self.event(Event::Conversations(ListUpdate {
            replace: true,
            settled: true,
            conversations: rows("conversations"),
            folders: rows("folders"),
            ..Default::default()
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typing(conversation: i64, user: i64, active: bool) -> Event {
        Event::Notification(
            "typing".into(),
            json!({"conversation":conversation, "user":user, "username":format!("用户{user}"), "typing":active}),
        )
    }

    #[test]
    fn typing_overlays_the_latest_subtitle_only_in_the_active_room() {
        let mut chat = Chat::default();
        chat.event(Event::Online(8));
        let mut rooms = json!({"conversations":[
            {"kind":"group","id":7,"member_count":4},
            {"kind":"direct","id":20,"user":7,"username":"alice"},
        ]});
        chat.listed(&rooms);
        chat.set_active(20);
        chat.event(typing(7, 7, true));
        chat.event(typing(20, 8, true));
        assert!(chat.state.subtitle.is_empty());
        chat.event(typing(20, 7, true));
        let presence =
            |online| Event::Notification("presence".into(), json!({"user":7, "online":online}));
        chat.event(presence(true));
        assert_eq!(chat.state.subtitle, "正在输入…");
        chat.event(typing(20, 7, false));
        assert_eq!(chat.state.subtitle, "在线");
        chat.event(typing(20, 7, true));
        chat.set_active(7);
        assert_eq!(chat.state.subtitle, "4 位成员");
        chat.event(typing(7, 7, true));
        chat.event(typing(7, 10, true));
        rooms["conversations"][0]["member_count"] = 5.into();
        chat.listed(&rooms);
        assert_eq!(chat.state.subtitle, "用户7、用户10正在输入…");
        chat.event(presence(false));
        assert_eq!(chat.state.subtitle, "用户10正在输入…");
        assert!(chat.tick_typing(Instant::now() + std::time::Duration::from_secs(6)));
        assert_eq!(chat.state.subtitle, "5 位成员");
        chat.event(typing(7, 10, true));
        chat.event(Event::Offline);
        chat.event(typing(7, 10, true));
        assert_eq!(chat.state.subtitle, "5 位成员");
        assert!(!chat.typing.is_active());
    }

    #[test]
    fn list_updates_arrive_from_the_session_without_any_request() {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        let (commands, mut sent) = tokio::sync::mpsc::channel(8);
        chat.session = Some(Session::new(
            Client::from_parts(commands, Default::default()),
            ReceiverStream::new(tokio::sync::mpsc::channel(1).1),
        ));
        chat.listed(&json!({"conversations":[
            {"kind":"group","id":7,"activity":9,"last":{"id":3}},
            {"kind":"group","id":8,"activity":5,"last":{"id":2}},
        ]}));
        let mut entry = json!({"kind":"group","id":8,"activity":20,"unread":1,"unread_mention":true,
            "last":{"id":4,"from":2,"text":"你好"}});
        chat.event(Event::Conversation(entry.clone()));
        let first = &chat.state().sidebar[0];
        assert_eq!((first.id, first.preview.as_str()), (8, "你好"));
        assert_eq!(first.unread_label, "@ 1");
        entry["unread"] = 0.into();
        entry["unread_mention"] = false.into();
        chat.event(Event::Conversation(entry));
        assert!(chat.state().sidebar[0].unread_label.is_empty());
        for event in ["message", "read"] {
            chat.event(Event::Notification(
                event.into(),
                json!({"conversation":9,"id":5,"from":2,"user":1,"message":5}),
            ));
        }
        assert!(sent.try_recv().is_err(), "会话列表由会话层更新");
    }

    #[test]
    fn a_partial_update_changes_only_its_rooms() {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.listed(&json!({"conversations":[
            {"kind":"group","id":7,"activity":9,"username":"甲"},
            {"kind":"group","id":8,"activity":5,"username":"乙"},
            {"kind":"group","id":9,"activity":3,"username":"丙"},
        ]}));
        chat.set_active(7);
        let update = |removed: Vec<i64>, settled| {
            Event::Conversations(ListUpdate {
                conversations: vec![
                    json!({"kind":"group","id":9,"activity":30,"username":"新名"}),
                    json!({"kind":"group","id":6,"activity":4,"username":"丁"}),
                ],
                removed,
                settled,
                ..Default::default()
            })
        };
        chat.event(update(vec![8], true));
        let rooms = |chat: &Chat| -> Vec<_> {
            assert!(
                chat.state
                    .rooms
                    .iter()
                    .map(|r| r.id)
                    .eq(chat.conversations.iter().map(|c| c["id"].as_i64().unwrap()))
            );
            chat.state
                .rooms
                .iter()
                .map(|r| (r.id, r.title.clone()))
                .collect()
        };
        let row = |id, title: &str| (id, title.to_owned());
        assert_eq!(rooms(&chat), [row(9, "新名"), row(7, "甲"), row(6, "丁")]);
        chat.event(update(vec![7], false));
        assert_eq!(chat.state.active, 7, "同步完成前保留打开的会话");
        chat.event(update(Vec::new(), true));
        assert_eq!(chat.state.active, 0);
    }

    #[test]
    fn a_saved_login_shows_its_rooms_and_messages_before_the_connection() {
        let mut chat = Chat::default();
        let (commands, _sent) = tokio::sync::mpsc::channel(64);
        chat.session = Some(Session::new(
            Client::from_parts(commands, Default::default()),
            ReceiverStream::new(tokio::sync::mpsc::channel(1).1),
        ));
        chat.event(Event::Restored(1));
        let room = json!({"kind":"direct","id":7,"user":2,"username":"甲","last":{"id":3}});
        chat.event(Event::Conversations(ListUpdate {
            replace: true,
            conversations: vec![room],
            ..Default::default()
        }));
        assert_eq!(chat.state().user, 1);
        assert!(!chat.state().online);
        let key = chat.state().sidebar[0].key.clone();
        assert!(chat.dispatch(Action::Sidebar { key }));
        let page = json!({"has_more":true,"has_newer":false,"messages":[
            {"id":2,"conversation":7,"from":2,"text":"早"},
            {"id":3,"conversation":7,"from":1,"text":"安"},
        ],"read_positions":[{"user":2,"message":3}]});
        let stored = |conversation| Event::StoredPage {
            conversation,
            result: page.clone(),
        };
        chat.event(stored(8));
        assert!(chat.state().messages.is_empty());
        chat.event(stored(7));
        assert!(!chat.state().loading && chat.state().more_history);
        assert_eq!(chat.state().messages.len(), 2);
        assert_eq!(chat.state().messages[1].receipt, Some(Receipt::Read));
        chat.event(Event::Online(1));
        assert_eq!(chat.state().rooms.len(), 1);
        assert_eq!(chat.state().messages.len(), 2, "联网不清空已显示的内容");
    }

    #[test]
    fn unsent_messages_stay_visible_in_their_room() {
        use chat_client::{OutboxState, Pending};
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.listed(&json!({"conversations":[{"kind":"group","id":7},{"kind":"group","id":8}]}));
        chat.set_active(7);
        chat.incoming(&json!({"id":3,"conversation":7,"from":2,"text":"收到"}));
        let item = |id, room, params: Value, state| {
            let mut params = params;
            params["conversation"] = Value::from(room);
            Pending {
                id,
                params,
                state,
                created: None,
            }
        };
        let revision = chat.state.anchor_revision;
        chat.event(Event::Outbox(vec![
            item(5, 7, json!({"text":"两行\n正文"}), OutboxState::Sending),
            item(6, 8, json!({"text":"别处"}), OutboxState::Queued),
        ]));
        assert_ne!(chat.state.anchor_revision, revision, "发送后跟随到末尾");
        let feed: Vec<_> = chat.state().feed().map(|m| (m.id, &*m.body)).collect();
        assert_eq!(feed, [(3, "收到"), (-5, "两行\n正文")]);
        assert_eq!(chat.state.sending[0].time, "正在发送");
        assert!(chat.state.sending[0].mine);

        let failed = OutboxState::Failed("已被禁言".into());
        chat.event(Event::Outbox(vec![
            item(5, 7, json!({"text":"两行\n正文"}), failed),
            item(6, 8, json!({"forward":4}), OutboxState::Queued),
        ]));
        assert!(chat.state.sending[0].time.starts_with("发送失败"));
        assert!(chat.dispatch(Action::MessageMenu { message: -5 }));
        assert_eq!(chat.state.tools.title, "草稿与发件箱");
        chat.set_active(8);
        assert_eq!(chat.state.sending[0].body, "[转发] 消息 #4");
        chat.event(Event::Outbox(Vec::new()));
        assert!(chat.state.sending.is_empty());
    }

    #[test]
    fn only_new_send_failures_are_reported() {
        use chat_client::{OutboxState, Pending};
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        let item = |id, state| Pending {
            id,
            params: json!({"conversation":2,"text":"正文"}),
            state,
            created: None,
        };
        let failed = |reason: &str| OutboxState::Failed(reason.into());
        let old = || item(1, failed("旧原因"));
        let mut notice = |items| {
            chat.state.notice.clear();
            chat.event(Event::Outbox(items));
            chat.state.notice.clone()
        };
        assert_eq!(notice(vec![old()]), "");
        assert_eq!(notice(vec![old(), item(2, OutboxState::Sending)]), "");
        assert_eq!(notice(vec![old()]), "", "发送成功不能提示旧失败");
        notice(vec![old(), item(3, OutboxState::Sending)]);
        assert_eq!(
            notice(vec![old(), item(3, failed("新原因"))]),
            "发送失败：新原因"
        );
        assert_eq!(notice(vec![old(), item(3, failed("新原因"))]), "");
        notice(vec![item(1, OutboxState::Sending)]);
        assert_eq!(notice(vec![old()]), "发送失败：旧原因", "重试后再次失败");
    }

    #[test]
    fn typing_only_starts_for_local_edits_with_permission() {
        let mut chat = Chat::default();
        chat.event(Event::Online(8));
        let mut rooms = json!({"conversations":[
            {"kind":"group","id":7},
            {"kind":"channel","id":9,"speech_role":2},
        ]});
        chat.listed(&rooms);
        chat.set_active(7);
        let edit = |id, text: &str| Action::Edit {
            id,
            text: text.into(),
        };
        chat.event(Event::Draft(chat_client::Draft {
            conversation: 7,
            text: "同步".into(),
            ..Default::default()
        }));
        assert!(!chat.dispatch(edit(7, "同步")));
        assert!(!chat.typing.is_active());
        chat.state.notice = "消息发送失败".into();
        assert!(chat.dispatch(edit(7, "修改")));
        assert!(chat.typing.is_active());
        chat.event(Event::CallFailed {
            method: "set_typing",
            reason: "提示失败".into(),
        });
        assert_eq!(chat.state.notice, "消息发送失败");
        assert!(chat.dispatch(edit(7, "")));
        assert!(!chat.typing.is_active());
        assert!(chat.dispatch(edit(7, "草稿")));
        chat.set_active(9);
        assert!(chat.dispatch(edit(9, "频道公告")));
        assert!(chat.typing.is_active());
        rooms["conversations"][1]["speech_role"] = 0.into();
        chat.listed(&rooms);
        assert!(!chat.typing.is_active());
        assert!(!chat.dispatch(edit(9, "订阅者")));
        let subtitle = chat.state.subtitle.clone();
        chat.event(typing(9, 7, true));
        assert_eq!(chat.state.subtitle, "正在输入…");
        chat.event(typing(9, 7, false));
        assert_eq!(chat.state.subtitle, subtitle);
        chat.set_active(7);
        assert_eq!(chat.state.draft, "草稿");
        assert!(!chat.typing.is_active());
        assert!(chat.dispatch(edit(7, "继续编辑")));
        rooms["conversations"][0]["group_muted"] = true.into();
        chat.listed(&rooms);
        assert!(!chat.dispatch(edit(7, "禁言")));
        assert!(!chat.typing.is_active());
        rooms["conversations"][0]["group_muted"] = false.into();
        chat.listed(&rooms);
        chat.event(Event::Offline);
        assert!(chat.dispatch(edit(7, "离线")));
        assert!(!chat.typing.is_active());
    }

    #[test]
    fn presence_tracks_direct_peers_across_refresh_and_disconnect() {
        let mut chat = Chat::at("ws://localhost".into());
        chat.event(Event::Online(8));
        let snapshot = |users: Value| Event::Reply {
            method: "get_presence",
            params: json!({}),
            result: json!({"users": users}),
        };
        let presence =
            |online| Event::Notification("presence".into(), json!({"user":7, "online":online}));
        let rooms = json!({"conversations":[
            {"kind":"group","id":7,"member_count":4},
            {"kind":"direct","id":20,"user":7,"username":"alice"},
            {"kind":"direct","id":21,"user":11,"username":"bob"},
        ]});
        chat.event(snapshot(json!([{"user":7,"online":true}])));
        chat.listed(&rooms);
        chat.set_active(20);
        assert_eq!(chat.state().subtitle, "在线");
        assert!(chat.state().rooms[1].peer_online);
        assert!(!chat.state().rooms[0].peer_online);
        assert!(!chat.state().rooms[2].peer_online);
        chat.event(presence(false));
        assert!(chat.state().subtitle.is_empty());
        assert!(!chat.state().rooms[1].peer_online);
        chat.event(presence(true));
        chat.listed(&rooms);
        assert_eq!(chat.state().subtitle, "在线");
        chat.set_active(7);
        chat.event(snapshot(json!([])));
        assert_eq!(chat.state().subtitle, "4 位成员");
        assert!(!chat.state().rooms[1].peer_online);
        chat.event(presence(true));
        chat.set_active(20);
        assert_eq!(chat.state().subtitle, "在线");
        chat.event(Event::Offline);
        assert!(!chat.state().rooms[1].peer_online);
        assert!(chat.state().subtitle.is_empty());
    }

    #[test]
    fn remarks_do_not_hide_the_original_nickname() {
        let mut chat = Chat::default();
        chat.state.user = 1;
        chat.listed(&json!({"conversations":[{"id":7,"kind":"direct","user":2,
            "username":"alice","nickname":"小云","remark":"同事"}]}));
        for query in ["同事", "ALICE", "小云"] {
            assert!(chat.dispatch(Action::FilterRooms {
                query: query.into()
            }));
            assert_eq!(
                chat.state().visible_rooms().next().map(|r| r.id),
                Some(7),
                "{query}"
            );
        }
    }

    #[test]
    fn room_filter_searches_the_full_preview_until_the_message_is_retracted() {
        let mut chat = Chat::default();
        chat.state.user = 1;
        let prefix = format!("{}👩‍💻", "字".repeat(47));
        let mut page = json!({"conversations":[
            {"id":7,"kind":"group","last":{"text":format!("{prefix}终稿")}},
            {"id":8,"kind":"group","last":{"attachment":{"filename":"方案.pdf"}}}
        ]});
        chat.listed(&page);
        assert_eq!(chat.state().rooms[0].preview, prefix);
        assert!(!json!(chat.state()).to_string().contains("终稿"));
        let filter = |query: &str| Action::FilterRooms {
            query: query.into(),
        };
        assert!(chat.dispatch(filter("[文件]")));
        let visible = |s: &State| s.visible_rooms().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(visible(chat.state()), [8]);
        assert!(chat.dispatch(filter("终稿")));
        assert_eq!(visible(chat.state()), [7]);
        page["conversations"][0]["last"]["deleted"] = true.into();
        chat.listed(&page);
        assert!(visible(chat.state()).is_empty());
        assert_eq!(chat.state().rooms[0].preview, "消息已撤回");
    }

    #[test]
    fn room_search_keeps_active_permissions_and_filters_refreshed_rows_offline() {
        let mut chat = Chat::default();
        chat.state.user = 8;
        let mut page = json!({"conversations":[
            {"id":1,"kind":"group","nickname":"设计组","last":{"text":"今天见"}},
            {"id":2,"kind":"direct","remark":"同事","username":"Alice"},
            {"id":3,"kind":"group","nickname":"讨论","last":{"text":"ALICE 的新方案"}},
            {"id":4,"kind":"group","nickname":"设计组","hidden":true}
        ]});
        chat.listed(&page);
        chat.set_active(1);
        chat.state.draft = "未发送".into();
        chat.state.notice = "连接中断".into();
        let visible = |s: &State| s.visible_rooms().map(|r| r.id).collect::<Vec<_>>();
        let filter = |query: &str| Action::FilterRooms {
            query: query.into(),
        };
        assert!(chat.dispatch(filter("  aLiCe ")));
        assert_eq!(visible(chat.state()), [2, 3]);
        page["conversations"][2]["last"]["text"] = "已更新".into();
        chat.listed(&page);
        assert_eq!(visible(chat.state()), [2]);
        assert!(chat.dispatch(filter("设计")));
        assert_eq!(visible(chat.state()), [1]);
        assert!(chat.dispatch(filter("缺失")));
        assert!(visible(chat.state()).is_empty());
        assert_eq!(chat.state.active, 1);
        assert!(chat.state.writable);
        assert_eq!(chat.state.draft, "未发送");
        assert_eq!(chat.state.notice, "连接中断");
        assert!(chat.dispatch(filter(" ")));
        assert_eq!(visible(chat.state()), [1, 2, 3]);
    }

    #[test]
    fn group_posting_respects_current_role_and_mute_deadline() {
        let mut chat = Chat::default();
        let later = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
            + 70_000;
        let mut group = json!({"id": 7, "kind":"group", "group_muted":true, "speech_role":0});
        for (role, muted, until, writable) in [
            (0, true, 0, false),
            (2, true, 0, true),
            (1, true, -1, true),
            (0, false, -1, false),
            (0, false, later, false),
            (0, false, 100, true),
        ] {
            group["speech_role"] = role.into();
            group["group_muted"] = muted.into();
            group["speech_until"] = until.into();
            chat.listed(&json!({"conversations":[group]}));
            chat.set_active(7);
            assert_eq!(chat.state.writable, writable, "{group}");
        }
    }

    #[test]
    fn receipts_follow_history_live_reads_edits_and_retractions() {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.listed(&json!({"conversations":[
            {"kind":"direct","id":7,"user":2},
            {"kind":"channel","id":8,"speech_role":2},
        ]}));
        chat.set_active(7);
        let mut message =
            json!({"conversation":7,"from":1,"id":10,"timestamp":1700000000000_i64,"text":"原文"});
        chat.reply("get_messages", json!({"conversation":7}), json!({
            "messages":[message,{"id":11,"from":2},{"id":12,"from":1,"edited_at":1,"timestamp":1700000000000_i64}],
            "read_positions":[{"user":1,"message":12},{"user":2,"message":9}]
        }));
        let rows = json!(chat.state().messages);
        assert_eq!(rows[0]["receipt"], "sent");
        assert!(rows[1]["receipt"].is_null());
        let time = chat.state().messages[0].time.clone();
        let edited = format!("已编辑 {time}");
        assert_eq!(chat.state().messages[2].time, edited);
        for (room, user, id) in [(8, 2, 12), (7, 1, 12), (7, 2, 10)] {
            chat.event(Event::Notification(
                "read".into(),
                json!({"conversation":room,"user":user,"message":id}),
            ));
        }
        chat.reply(
            "get_messages",
            json!({"conversation":7,"before":10}),
            json!({
                "messages":[{"id":9,"from":1}],"read_positions":[{"user":2,"message":8}]
            }),
        );
        let rows = json!(chat.state().messages);
        assert_eq!(rows[0]["receipt"], "read");
        assert_eq!(rows[1]["receipt"], "read");
        assert_eq!(rows[3]["receipt"], "sent");
        message["edited_at"] = 1.into();
        message["text"] = "修改".into();
        chat.event(Event::Notification(
            "message_updated".into(),
            message.clone(),
        ));
        assert_eq!(chat.state().messages[1].time, edited);
        assert_eq!(chat.state().messages[1].receipt, Some(Receipt::Read));
        message["deleted"] = true.into();
        chat.event(Event::Notification("message_updated".into(), message));
        assert_eq!(chat.state().messages[1].time, time);
        assert_eq!(chat.state().messages[1].receipt, None);
        chat.set_active(8);
        chat.reply(
            "send_message",
            json!({"conversation":8}),
            json!({"conversation":8,"from":1,"id":9}),
        );
        chat.event(Event::Notification(
            "read".into(),
            json!({"conversation":8,"user":2,"message":12}),
        ));
        assert_eq!(chat.state().messages[0].receipt, Some(Receipt::Sent));
    }

    #[test]
    fn group_receipts_and_typing_follow_current_members() {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.listed(&json!({"conversations":[
            {"kind":"group","id":7,"member_count":3},
            {"kind":"group","id":8,"member_count":3}
        ]}));
        chat.set_active(7);
        chat.incoming(&json!({"conversation":7,"from":1,"id":10}));
        chat.event(Event::Notification(
            "read".into(),
            json!({"conversation":7,"user":2,"message":10}),
        ));
        let members = json!({"members":[{"id":2,"joined_message_id":9}]});
        chat.reply("get_members", json!({"conversation":8}), members.clone());
        assert_eq!(chat.state().messages[0].receipt, Some(Receipt::Sent));
        chat.reply("get_members", json!({"conversation":7}), members.clone());
        assert_eq!(chat.state().messages[0].receipt, Some(Receipt::Read));
        chat.event(typing(7, 2, true));
        assert_eq!(chat.state().subtitle, "用户2正在输入…");
        chat.reply(
            "get_members",
            json!({"conversation":7}),
            json!({"members":[{"id":1,"joined_message_id":0}]}),
        );
        assert_eq!(chat.state().messages[0].receipt, Some(Receipt::Sent));
        assert_eq!(chat.state().subtitle, "3 位成员");
        chat.set_active(8);
        chat.reply("get_members", json!({"conversation":8}), members);
        chat.incoming(&json!({"conversation":8,"from":1,"id":10}));
        assert_eq!(chat.state().messages[0].receipt, Some(Receipt::Sent));
    }

    #[test]
    fn retraction_splits_adjacent_messages_even_across_pages() {
        let mut chat = Chat::default();
        chat.set_active(7);
        let message = |id| {
            json!({"conversation":7,"id":id,"from":2,
            "username":"作者","timestamp":1700000000000_i64,"text":"公告"})
        };
        for (params, messages) in [
            (json!({"conversation":7}), vec![message(3), message(4)]),
            (
                json!({"conversation":7,"before":3}),
                vec![message(1), message(2)],
            ),
        ] {
            chat.event(Event::Reply {
                method: "get_messages",
                params,
                result: json!({"messages":messages}),
            });
        }
        assert!(
            chat.state().messages[1..]
                .iter()
                .all(|m| m.heading.is_empty())
        );
        let mut removed = message(2);
        removed["deleted"] = true.into();
        chat.event(Event::Notification("message_updated".into(), removed));
        let rows = &chat.state().messages;
        assert_eq!(rows[1].body, "消息已撤回");
        assert!(rows[0].show_avatar);
        assert!(!rows[1].show_avatar);
        assert!(rows[1].heading.is_empty());
        assert!(rows[2].heading.starts_with("作者"));
        assert!(rows[3].heading.is_empty());
    }

    #[test]
    fn edits_and_retractions_survive_stale_delivery() {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.listed(&json!({"conversations":[{"kind":"direct","id":7,"user":2}]}));
        chat.set_active(7);
        let original = json!({"conversation":7,"id":10,"from":1,"text":"原文"});
        let page = json!({"messages":[original],"read_positions":[{"user":2,"message":10}]});
        let edit = |time, text: &str| {
            Event::Notification(
                "message_updated".into(),
                json!({"conversation":7,"id":10,"from":1,"text":text,"edited_at":time}),
            )
        };
        chat.event(edit(20, "新稿"));
        chat.event(edit(10, "旧稿"));
        chat.reply(
            "get_messages",
            json!({"conversation":8}),
            json!({"messages":[]}),
        );
        assert!(chat.state().messages.is_empty());
        chat.reply("get_messages", json!({"conversation":7}), page.clone());
        let row = &chat.state().messages[0];
        assert_eq!(row.body, "新稿");
        assert!(row.time.starts_with("已编辑"));
        assert_eq!(row.receipt, Some(Receipt::Read));

        chat.event(edit(30, "定稿"));
        chat.event(edit(20, "新稿"));
        chat.event(Event::Notification("message".into(), original.clone()));
        assert_eq!(chat.state().messages[0].body, "定稿");

        chat.event(Event::Notification(
            "message_updated".into(),
            json!({"conversation":7,"id":10,"from":1,"deleted":true}),
        ));
        chat.event(edit(30, "定稿"));
        chat.reply("send_message", json!({"conversation":7}), original);
        chat.reply("get_messages", json!({"conversation":7}), page);
        let row = &chat.state().messages[0];
        assert_eq!(row.body, "消息已撤回");
        assert!(!row.time.starts_with("已编辑"));
        assert_eq!(row.receipt, None);
    }

    #[test]
    fn update_keeps_loaded_history_and_skips_unloaded_rows() {
        let mut chat = Chat::default();
        chat.state.active = 7;
        chat.state.messages = (10..=80)
            .map(|id| Message {
                id,
                ..Default::default()
            })
            .collect();
        for id in [9, 10] {
            chat.event(Event::Notification(
                "message_updated".into(),
                json!({
                    "conversation":7, "id":id, "timestamp": 42, "edited_at":43, "text":"修改"
                }),
            ));
        }
        assert_eq!(chat.state.messages.len(), 71);
        assert_eq!(chat.state.messages[0].id, 10);
        assert_eq!(chat.state.messages[0].body, "修改");
    }
}
