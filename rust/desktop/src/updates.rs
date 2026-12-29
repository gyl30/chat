use super::*;
use chat_client::{
    Readers,
    conversations::{self, ListChange},
};

impl App {
    fn reload_contacts(&mut self) {
        for method in [
            "get_contacts",
            "get_friend_requests",
            "get_presence",
            "list_blocked_users",
        ] {
            self.call(method, json!({}));
        }
    }

    fn reload_chats(&mut self) {
        if self.data.refresh.is_some() {
            self.data.refresh_again = true;
        } else if self.submit(Command::Call(
            "get_conversations",
            json!({"include_hidden":true}),
        )) {
            self.data.refresh = Some(Vec::new());
        }
    }

    fn apply_list_change(&mut self, change: ListChange) {
        // 正在返回的列表可能早于这次变化，收完后需要再拉取一次。
        if change == ListChange::Reload || self.data.refresh.is_some() {
            self.reload_chats();
        }
    }

    pub fn open(&mut self, id: i64, anchor: Option<i64>) -> Task<Action> {
        let (typing, receipts) = if id == self.timeline.id {
            (
                std::mem::take(&mut self.timeline.typing),
                std::mem::take(&mut self.timeline.receipts),
            )
        } else {
            self.stop_typing();
            self.page_changes.clear();
            Default::default()
        };
        self.remember();
        let mut back = Vec::new();
        if id == self.timeline.id && anchor.is_some() {
            back = std::mem::take(&mut self.timeline.back);
            if let Some(top) = self.timeline.top {
                back.push(top)
            }
        }
        let restore = if anchor.is_none() {
            self.positions.remove(&id)
        } else {
            None
        };
        self.media.stop();
        self.page = Page::Chat;
        self.capture.cancel();
        self.files.picture = None;
        if self.timeline.id != id {
            self.form.poll = Default::default();
        }
        self.files.switch_staging(self.timeline.id, id);
        if self.timeline.id != id {
            self.keep_timeline();
        }
        self.confirm = None;
        self.info.clear();
        self.timeline = Timeline {
            id,
            anchor,
            restore,
            back,
            typing,
            receipts,
            ..Timeline::default()
        };
        let shown = self.show_recent();
        let draft = self
            .drafts
            .get(&id)
            .map(|d| d.text.clone())
            .unwrap_or_default();
        self.load_editor(&draft);
        self.data.members.clear();
        let readers = Readers::of(self.conversation());
        self.timeline.receipts.set_readers(readers);
        if readers == Readers::Group {
            self.call("get_members", json!({"conversation":id}));
        }
        self.data.invite.clear();
        self.data.join_requests.clear();
        self.load_page();
        if self.conversation()["marked_unread"] == true {
            self.call("set_unread_mark", json!({"conversation":id,"marked":false}));
        }
        let focus = operation::focus("compose");
        if !shown {
            return focus;
        }
        focus.chain(match self.timeline.restore {
            Some(pos) => self.timeline.measure(Some(pos), false),
            None => self.timeline.latest(),
        })
    }

    pub fn show(&mut self, page: Page) -> Task<Action> {
        self.confirm = None;
        self.info.clear();
        self.media.stop();
        self.form.members.clear();
        match page {
            Page::Channels => self.browse_channels(false),
            Page::Contacts => {
                self.form.search.clear();
                self.data.users.clear();
                self.reload_contacts()
            }
            Page::NewGroup => {
                self.form.title.clear();
                self.form.token.clear()
            }
            Page::Person(user) => {
                self.form.remark =
                    string(&find(items(&self.data.contacts["users"]), user)["remark"]).into();
                self.data.profile = Value::Null;
                self.call("get_user_profile", json!({"user":user}));
            }
            Page::Settings => {
                self.call("get_user_profile", json!({"user":self.user}));
                self.call("list_login_sessions", json!({}));
                self.call("list_blocked_users", json!({}));
            }
            Page::Bookmarks => {
                self.form.search.clear();
                self.call("list_message_bookmarks", json!({}));
            }
            Page::Details => {
                let id = self.timeline.id;
                self.form.title = string(&self.conversation()["username"]).into();
                self.form.notice = string(&self.conversation()["announcement"]).into();
                self.form.about = string(&self.conversation()["description"]).into();
                if self.access(id) == Access::Group {
                    self.call("get_members", json!({"conversation":id}));
                }
                if self.access(id) == Access::Group
                    && number(&self.conversation()["speech_role"]) > 0
                {
                    self.call("get_group_invite", json!({"conversation":id}));
                    self.call("get_group_join_requests", json!({"conversation":id}));
                }
            }
            Page::Chat => {
                if self.conversation()["kind"] == "group" {
                    self.call("get_members", json!({"conversation":self.timeline.id}));
                }
                self.page = page;
                return operation::focus("compose")
                    .chain(self.timeline.measure(self.timeline.top, false));
            }
            _ => {}
        }
        self.page = page;
        operation::snap_to("panels", iced::widget::scrollable::RelativeOffset::START)
    }

    fn draft(&mut self, d: Draft) {
        let current = self.drafts.get(&d.conversation);
        if current.is_some_and(|local| local.edited > d.edited) {
            return;
        }
        if self.timeline.id == d.conversation {
            if current.is_none_or(|local| local.text != d.text) {
                self.stop_typing();
            }
            self.load_editor(&d.text);
        }
        self.drafts.insert(d.conversation, d);
    }

    pub fn event(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::Online(user) => {
                if self.user == 0 && self.client.is_some() {
                    self.account.remember();
                }
                self.account.registration = None;
                self.connected = true;
                if self.timeline.menu == Menu::Message {
                    self.query_bookmark();
                }
                self.user = user;
                self.info.clear();
                self.reload_contacts();
                self.reload_chats();
                self.call("get_drafts", json!({}));
                if self.timeline.id != 0 {
                    if self.access(self.timeline.id) == Access::Group {
                        self.call("get_members", json!({"conversation":self.timeline.id}));
                    }
                    if self.timeline.restore.is_none() && self.timeline.scrolled_up {
                        self.timeline.restore = self.timeline.top;
                    }
                    self.load_page();
                }
            }
            Event::Offline => {
                self.timeline.bookmark = chat::Bookmark::Unavailable;
                self.pending_bookmark_queries = 0;
                self.voters.loading = false;
                self.pending_votes.clear();
                self.data.presence.clear();
                self.timeline.typing.clear();
                self.timeline.loading = false;
                self.timeline.opening = false;
                self.page_changes = Default::default();
                self.data.refresh = None;
                self.data.refresh_again = false;
                self.channels.loading = false;
                self.channels.creating = false;
                self.connected = false;
                self.data.permissions_synced = false;
                self.info = "连接中断，正在重连。文字消息可排队发送。".into()
            }
            Event::Error(e) => self.info = e,
            Event::CallFailed { method, reason } => {
                match method {
                    "set_typing" => return Task::none(),
                    "get_message_bookmark" => self.finish_bookmark_query(0, None),
                    "get_poll_voters" => self.voters.loading = false,
                    "vote_poll" => {
                        self.pending_votes.pop_front();
                    }
                    "get_messages" => {
                        self.timeline.loading = false;
                        // 先显示的内容仍可继续向前翻页。
                        self.timeline.has_more |= std::mem::take(&mut self.timeline.opening);
                        let room = self.page_changes.finish_failed();
                        if self.connected
                            && room == Some(self.timeline.id)
                            && self.timeline.abandon_position()
                        {
                            self.go_latest();
                            self.info = "该位置的消息已不可用，已转到最新消息".into();
                            return Task::none();
                        }
                    }
                    "list_channels" => self.channels.loading = false,
                    "create_channel" => self.channels.creating = false,
                    "get_conversations" => {
                        self.data.refresh = None;
                        self.data.refresh_again = false;
                    }
                    _ => {}
                }
                self.info = reason;
            }
            Event::LoggedOut(info) => {
                *self = Self {
                    account: std::mem::take(&mut self.account),
                    desktop: std::mem::take(&mut self.desktop),
                    focused: self.focused,
                    appearance: self.appearance,
                    background: self.background,
                    control_enter: self.control_enter,
                    reduce_motion: self.reduce_motion,
                    system_theme: self.system_theme,
                    info,
                    ..Self::default()
                };
            }
            Event::Uploads(uploads) => self.files.uploads = uploads,
            Event::Outbox(queue) => {
                self.pending = queue;
                let timeline = &self.timeline;
                if timeline.id != 0
                    && timeline.anchor.is_none()
                    && timeline.restore.is_none()
                    && !timeline.scrolled_up
                    && !timeline.has_newer
                {
                    return timeline.latest();
                }
            }
            Event::Draft(d) => self.draft(d),
            Event::DraftAdjusted { submitted, draft } => {
                let id = draft.conversation;
                if self.drafts.get(&id).is_some_and(|d| d.edited == submitted) {
                    self.drafts.remove(&id);
                    self.draft(draft);
                }
            }
            Event::QueueFailed(mut d, reason) => {
                let id = d.conversation;
                if let Some(current) = self.drafts.get(&id) {
                    d.edited = current.edited.saturating_add(1);
                    if !current.text.is_empty() {
                        d.text.push('\n');
                        d.text.push_str(&current.text);
                    }
                }
                self.draft(d);
                self.unsaved.insert(id);
                self.info = reason;
            }
            Event::Queued(d) => {
                self.draft(Draft {
                    conversation: d.conversation,
                    edited: d.edited.saturating_add(1),
                    ..Draft::default()
                });
                if self.timeline.id == d.conversation {
                    if self.timeline.anchor.is_some() || self.timeline.has_newer {
                        self.go_latest();
                    }
                    return self.timeline.latest();
                }
            }
            Event::Notification(method, p) => return self.notification(&method, p),
            Event::Reply {
                method,
                params,
                result,
            } => return self.reply(method, params, result),
        }
        Task::none()
    }

    pub fn incoming(&mut self, mut v: Value) -> Task<Action> {
        let change = conversations::receive_message(&mut self.data.conversations, &v, self.user);
        self.apply_list_change(change);
        if v["conversation"] != self.timeline.id
            || self.timeline.anchor.is_some()
            || self.timeline.has_newer
        {
            return Task::none();
        }
        if number(&v["id"]) <= 0 || v["hidden"] == true {
            return Task::none();
        }
        let index = self.timeline.reconcile(&mut v, &self.page_changes);
        let mine = v["from"] == self.user;
        self.timeline.parse(&v);
        match index {
            Ok(i) => {
                self.timeline.messages[i] = v;
                return Task::none();
            }
            Err(i) => self.timeline.messages.insert(i, v),
        }
        if self.timeline.scrolled_up && !mine {
            return Task::none();
        }
        self.timeline.scrolled_up = false;
        if self.timeline.messages.len() > 200 {
            let oldest = self.timeline.messages.remove(0);
            self.timeline.markdown.remove(&number(&oldest["id"]));
            self.timeline.has_more = true
        }
        self.timeline.latest()
    }

    pub(super) fn close_timeline(&mut self) {
        self.stop_typing();
        self.media.stop();
        self.files.clear_staging();
        self.files.picture = None;
        self.capture.cancel();
        self.confirm = None;
        self.form.poll = Default::default();
        self.timeline = Timeline::default();
        self.page_changes.clear();
        self.page = Page::Chat;
    }

    fn remove_conversation(&mut self, id: i64) {
        if self.quick_scope == Some(id) {
            self.quick_scope = None;
        }
        self.files.forget_staging(id);
        self.unsaved.remove(&id);
        self.drafts.remove(&id);
        self.positions.remove(&id);
        self.recent.take(id);
        self.data.conversations.retain(|c| c["id"] != id);
        self.hits.retain(|m| m["conversation"] != id);
        self.bookmarks
            .retain(|entry| entry["source"]["conversation"] != id);
        if self.timeline.id == id {
            self.close_timeline();
        }
    }

    fn notification(&mut self, method: &str, p: Value) -> Task<Action> {
        let active = p["conversation"] == self.timeline.id;
        match method {
            "message" => return self.incoming(p),
            "message_updated" => {
                self.reload_chats();
                if active {
                    self.timeline.update_message(p, &mut self.page_changes);
                } else {
                    self.recent.take(number(&p["conversation"]));
                }
            }
            "poll_updated" if active => self.update_poll(number(&p["message"]), &p["summary"]),
            "reaction" if active => return self.update_reactions(&p),
            "conversation_view" | "conversation" | "join_request" => {
                self.reload_chats();
                if p["action"] == "clear" {
                    self.recent.take(number(&p["conversation"]));
                }
                if method == "conversation" && self.page == Page::Channels {
                    self.refresh_channel(number(&p["conversation"]));
                }
                if p["removed"] == true {
                    self.remove_conversation(number(&p["conversation"]));
                } else if active {
                    if matches!(string(&p["action"]), "hidden" | "hide") {
                        self.close_timeline();
                    } else if method == "conversation"
                        && self.access(self.timeline.id) == Access::Group
                    {
                        self.call("get_members", json!({"conversation":self.timeline.id}));
                    } else if p["action"] == "clear" {
                        self.timeline.messages.clear();
                        self.timeline.markdown.clear();
                        self.page_changes.clear();
                        self.go_latest();
                    }
                }
            }
            "typing" if self.connected && self.access(self.timeline.id) != Access::Unknown => {
                self.timeline
                    .typing
                    .observe(&p, self.timeline.id, self.user, Instant::now());
            }
            "read" => {
                if active {
                    self.timeline.receipts.observe(&p, self.user);
                }
                // 本账号在其他窗口或设备上已读。
                if p["user"] == self.user {
                    self.sync_read(&p, number(&p["message"]));
                }
            }
            "presence" => {
                self.data.presence.update(&p);
                self.timeline.typing.update_presence(&p);
            }
            "contacts_changed" | "friendship" | "profile_changed" | "blocks_changed" | "avatar" => {
                self.reload_contacts();
                self.reload_chats()
            }
            "login_sessions_changed" if self.page == Page::Settings => {
                self.call("list_login_sessions", json!({}))
            }
            "message_bookmark_changed" => {
                if self.timeline.menu == Menu::Message && p["message"] == self.timeline.selected {
                    self.query_bookmark();
                }
                if self.page == Page::Bookmarks {
                    self.reload_bookmarks();
                }
            }
            "draft_changed" => {
                if let Ok(d) = serde_json::from_value(p) {
                    self.draft(d)
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn sync_read(&mut self, params: &Value, message: i64) {
        let change = conversations::mark_read(
            &mut self.data.conversations,
            number(&params["conversation"]),
            message,
        );
        self.apply_list_change(change);
    }

    fn update_reactions(&mut self, update: &Value) -> Task<Action> {
        self.timeline
            .update_reactions(update, &mut self.page_changes);
        // 回应会撑高气泡，停在末尾的读者应继续看到末尾。
        if self.timeline.scrolled_up {
            Task::none()
        } else {
            self.timeline.latest()
        }
    }

    fn refresh_posting_access(&mut self) {
        if self.media.recording() && !self.can_type() {
            self.media.stop();
            self.info = "当前会话无法发送语音，录音已取消".into();
        }
        if self.access(self.timeline.id) == Access::Unknown {
            self.timeline.typing.clear();
        } else if !self.can_type() {
            self.timeline.typing.cancel_local();
        }
    }

    fn reply(&mut self, method: &str, p: Value, r: Value) -> Task<Action> {
        let active = p["conversation"] == self.timeline.id;
        match method {
            "list_channels" => self.receive_channels(&p, r),
            "create_channel" | "subscribe_channel" => {
                let id = if method == "create_channel" {
                    self.channels.creating = false;
                    self.channels.title.clear();
                    self.channels.show_create = false;
                    number(&r["conversation"])
                } else {
                    number(&p["conversation"])
                };
                self.reload_chats();
                if id > 0 {
                    return self.open(id, None);
                }
            }
            "unsubscribe_channel" | "delete_channel" => {
                self.reload_chats();
                let id = number(&p["conversation"]);
                self.remove_conversation(id);
                if active || (self.timeline.id == 0 && self.page == Page::Chat) {
                    if !self.refresh_channel(id) {
                        return self.show(Page::Channels);
                    }
                    self.info.clear();
                    self.page = Page::Channels;
                }
            }
            "get_contacts" => self.data.contacts = r,
            "get_friend_requests" => self.data.requests = r,
            "get_presence" => {
                self.data.presence.replace(&r);
                self.timeline.typing.update_presence(&r);
            }
            "list_blocked_users" => {
                self.data.blocks = items(&r["users"]).to_vec();
                self.refresh_posting_access();
            }
            "get_conversations" => {
                let previous = self.access(self.timeline.id);
                if !p["before"].is_null() && self.data.refresh.is_none() {
                    return Task::none();
                }
                let rows = self.data.refresh.get_or_insert_default();
                if p["before"].is_null() {
                    rows.clear()
                }
                rows.extend_from_slice(items(&r["conversations"]));
                if r["next"].is_object() && p["before"] != r["next"] {
                    if !self.submit(Command::Call(
                        "get_conversations",
                        json!({"before":r["next"],"include_hidden":true}),
                    )) {
                        self.data.refresh = None;
                    }
                } else {
                    let conversations = self.data.refresh.take().unwrap_or_default();
                    let refresh_again = std::mem::take(&mut self.data.refresh_again);
                    if previous.channel() && find(&conversations, self.timeline.id).is_null() {
                        if refresh_again {
                            self.reload_chats();
                            return Task::none();
                        }
                        self.remove_conversation(self.timeline.id);
                    }
                    self.files.retain_staging(&conversations);
                    self.data.conversations = conversations;
                    self.data.conversations_at = Some(Instant::now());
                    self.data.permissions_synced = !refresh_again;
                    let readers = Readers::of(self.conversation());
                    self.timeline.receipts.set_readers(readers);
                    self.refresh_posting_access();
                    self.data.folders = items(&r["folders"]).to_vec();
                    if refresh_again {
                        self.reload_chats()
                    }
                    if previous == Access::Unknown
                        && self.page == Page::Chat
                        && self.access(self.timeline.id).writable()
                    {
                        if self.access(self.timeline.id) == Access::Group {
                            self.call("get_members", json!({"conversation":self.timeline.id}));
                        }
                        return operation::focus("compose");
                    }
                }
            }
            "get_messages" => {
                let task = if active {
                    self.timeline
                        .replace_page(&p, &r, self.user, &self.page_changes)
                } else {
                    Task::none()
                };
                self.page_changes.finish_reply(number(&p["conversation"]));
                return task;
            }
            "get_poll_voters" => {
                if active && self.page == Page::Voters && self.voters.matches(&p) {
                    self.voters.loading = false;
                    if self.voters.refresh {
                        self.load_voters(self.voters.params.clone());
                        return Task::none();
                    }
                    if p["after"].is_null() {
                        self.voters.members.clear()
                    }
                    self.voters.next = number(&r["next"]);
                    self.voters.members.extend_from_slice(items(&r["members"]));
                }
            }
            "set_typing" | "get_drafts" => {}
            "pause_attachment" => {}
            "cancel_attachment" => self.files.cancelled(number(&p["upload"])),
            "mark_read" => {
                self.sync_read(&p, number(&r["message"]));
            }
            "get_members" => {
                if active {
                    self.timeline.typing.retain_members(items(&r["members"]));
                    self.timeline.receipts.replace_members(items(&r["members"]));
                }
                if (active && self.page != Page::Search)
                    || (self.page == Page::Search
                        && self.search.scope == p["conversation"].as_i64())
                {
                    self.data.members_room = number(&p["conversation"]);
                    self.data.members = items(&r["members"]).to_vec()
                }
            }
            "get_group_join_requests" => {
                if active {
                    self.data.join_requests = items(&r["requests"]).to_vec()
                }
            }
            "search_users" => self.data.users = items(&r["users"]).to_vec(),
            "message_search_scopes" => self.search.scopes = items(&r).to_vec(),
            "search_all_messages" => {
                self.search.previous = p.clone();
                if p["before"].is_null() {
                    self.hits.clear();
                }
                self.hits.extend_from_slice(items(&r["messages"]));
                self.next_search = r["next_before"].as_i64()
            }
            "list_message_bookmarks" => {
                self.search.previous_saved = p.clone();
                if p["before"].is_null() {
                    self.bookmarks.clear();
                }
                self.bookmarks.extend_from_slice(items(&r["bookmarks"]));
                self.next_bookmark = r["next_before"].as_i64()
            }
            "get_forwarded_messages" if active => {
                let first = p["after"].is_null();
                if first {
                    self.bundle.clear();
                    self.bundle_id = number(&p["message"]);
                }
                self.bundle.extend_from_slice(items(&r["items"]));
                self.next_bundle = (number(&r["next"]) > 0).then(|| {
                    json!({
                        "conversation":p["conversation"],"message":p["message"],"after":r["next"]
                    })
                });
                if first {
                    return self.show(Page::Bundle);
                }
            }
            "get_message_bookmark" => {
                self.finish_bookmark_query(
                    number(&p["message"]),
                    r["bookmarked"]
                        .as_bool()
                        .filter(|_| r["message"] == p["message"]),
                );
            }
            "set_message_bookmark" => {
                self.info = if p["bookmarked"] == true {
                    "已收藏"
                } else {
                    "已取消收藏"
                }
                .into();
                if p["message"] == self.timeline.selected && self.timeline.menu == Menu::Closed {
                    self.timeline.selected = 0;
                }
                if self.page == Page::Bookmarks {
                    self.reload_bookmarks();
                }
            }
            "send_friend_request"
            | "respond_friend_request"
            | "remove_contact"
            | "set_friend_remark"
            | "create_friend_group"
            | "rename_friend_group"
            | "delete_friend_group"
            | "move_friend"
            | "block_user"
            | "unblock_user" => {
                self.info = if method == "send_friend_request" {
                    "已提交好友申请"
                } else {
                    "已更新联系人"
                }
                .into();
                self.reload_contacts();
                self.reload_chats();
                if method == "remove_contact" {
                    self.page = Page::Contacts
                }
            }
            "open_direct_conversation" | "create_group" | "join_group" => {
                self.reload_chats();
                if r["state"] == "pending" || number(&r["conversation"]) <= 0 {
                    self.info = "已提交入群申请".into()
                } else {
                    return self.open(number(&r["conversation"]), None);
                }
            }
            "get_user_profile" => {
                if r["id"] == self.user {
                    self.form.nickname = string(&r["nickname"]).into();
                    self.form.signature = string(&r["signature"]).into();
                } else {
                    self.data.profile = r
                }
            }
            "set_user_profile" => {
                self.info = "个人资料已保存".into();
                self.reload_contacts();
                self.reload_chats();
            }
            "list_login_sessions" => self.data.devices = items(&r["sessions"]).to_vec(),
            "revoke_login_session" | "revoke_other_login_sessions" | "change_password" => {
                self.info = "账号安全设置已更新".into();
                self.call("list_login_sessions", json!({}));
            }
            "get_group_invite" | "create_group_invite" | "revoke_group_invite" => {
                if active {
                    self.data.invite = string(&r["token"]).into()
                }
            }
            "send_message" => {
                if active && self.timeline.anchor.is_some() {
                    self.reload_chats();
                    self.go_latest();
                    return Task::none();
                }
                return self.incoming(r);
            }
            "delete_message" | "edit_message" => {
                self.reload_chats();
                if active {
                    self.timeline.selected = 0;
                    self.timeline.update_message(r, &mut self.page_changes);
                }
            }
            "vote_poll" | "close_poll" | "get_poll" => {
                if method == "vote_poll" {
                    self.pending_votes.pop_front();
                }
                if active {
                    self.update_poll(number(&p["message"]), &r["summary"]);
                }
            }
            "set_message_reaction" => {
                if active {
                    self.timeline.selected = 0;
                    return self.update_reactions(&r);
                }
            }
            "clear_history" => {
                self.reload_chats();
                if active {
                    self.timeline.selected = 0;
                    self.go_latest();
                }
            }
            "leave_group" | "dissolve_group" | "hide_conversation" => {
                self.reload_chats();
                if active {
                    self.close_timeline();
                }
            }
            _ => {
                self.info = "已更新".into();
                self.reload_chats();
                if self.page == Page::Details
                    && active
                    && self.access(self.timeline.id) == Access::Group
                {
                    self.call("get_members", json!({"conversation":self.timeline.id}));
                    if method == "respond_group_join_request" {
                        self.call(
                            "get_group_join_requests",
                            json!({"conversation":self.timeline.id}),
                        );
                    }
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmark_replies_only_change_the_matching_open_menu() {
        let mut app = App::default();
        app.timeline.id = 7;
        app.timeline.messages = vec![json!({"id":10}), json!({"id":11})];
        let _ = app.update(Action::Context(10));
        let reply = |app: &mut App, id, saved: bool| {
            let _ = app.reply(
                "get_message_bookmark",
                json!({"message":id}),
                json!({"message":id,"bookmarked":saved}),
            );
        };
        app.timeline.bookmark = chat::Bookmark::Loading;
        app.pending_bookmark_queries = 2;
        reply(&mut app, 10, false);
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Loading);
        reply(&mut app, 10, true);
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Known(true));
        let _ = app.update(Action::Context(11));
        reply(&mut app, 10, false);
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Unavailable);
        reply(&mut app, 11, false);
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Known(false));
        let _ = app.notification("message_bookmark_changed", json!({"message":10}));
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Known(false));
        let _ = app.notification("message_bookmark_changed", json!({"message":11}));
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Unavailable);
        let _ = app.reply(
            "set_message_bookmark",
            json!({"message":10,"bookmarked":false}),
            Value::Null,
        );
        assert_eq!(app.timeline.selected, 11);
        let _ = app.update(Action::Escape);
        reply(&mut app, 11, true);
        assert_eq!(app.timeline.bookmark, chat::Bookmark::Unavailable);
    }

    #[test]
    fn poll_updates_merge_during_history_loading_without_moving_the_reader() {
        let mut app = App::default();
        app.timeline.id = 7;
        app.page_changes.begin(7);
        let event = |room, revision| json!({"conversation":room,"message":10,"summary":{"revision":revision}});
        let _ = app.notification("poll_updated", event(7, 3));
        let _ = app.notification("poll_updated", event(8, 8));
        let row = json!({"id":10,"content":"poll","text":"标题","poll":{"revision":1}});
        let _ = app.reply(
            "get_messages",
            json!({"conversation":7,"around":10}),
            json!({"messages":[row],"has_newer":true}),
        );
        assert_eq!(app.timeline.messages[0]["poll"]["revision"], 3);
        let p = json!({"conversation":7,"message":10});
        let _ = app.reply(
            "vote_poll",
            p.clone(),
            json!({"summary":{"revision":4,"selection":2}}),
        );
        let _ = app.notification("poll_updated", event(7, 2));
        assert_eq!(app.timeline.messages[0]["poll"]["selection"], 2);
        let _ = app.reply(
            "close_poll",
            p,
            json!({"summary":{"revision":5,"closed":true}}),
        );
        assert_eq!(app.timeline.messages[0]["poll"]["closed"], true);
        assert_eq!(app.timeline.messages[0]["text"], "标题");
        assert_eq!(app.timeline.anchor, Some(10));
        assert!(app.timeline.has_newer);
        let _ = app.notification(
            "message_updated",
            json!({"conversation":7,"id":10,"deleted":true}),
        );
        let _ = app.notification("poll_updated", event(7, 6));
        assert!(app.timeline.messages[0]["poll"].is_null());
    }

    #[test]
    fn voters_keep_unaffected_pages_and_discard_outdated_requests() {
        let mut app = App::default();
        app.timeline.id = 7;
        let summary = |revision, votes| {
            json!({"revision":revision,"selection":1,"anonymous":false,
            "participants":3,"options":[{"position":1,"votes":votes}]})
        };
        app.timeline.messages = vec![json!({"id":10,"content":"poll","poll":summary(1, 2)})];
        let params = json!({"conversation":7,"message":10,"choice":1});
        app.load_voters(params.clone());
        let _ = app.reply(
            "get_poll_voters",
            params.clone(),
            json!({"members":[{"id":3}],"next":3}),
        );
        app.update_poll(10, &summary(2, 2));
        assert_eq!(app.voters.members.len(), 1);
        assert_eq!(app.voters.next, 3);
        app.voters.loading = true;
        app.update_poll(10, &summary(3, 1));
        assert!(app.voters.refresh);
        let mut next = params;
        next["after"] = 3.into();
        let _ = app.reply("get_poll_voters", next, json!({"members":[{"id":4}]}));
        assert!(app.voters.members.is_empty());
        assert!(!app.voters.refresh);
        assert_eq!(app.voters.next, 0);
    }

    #[test]
    fn voters_ignore_obsolete_choices_and_close_when_results_are_no_longer_visible() {
        let mut app = App::default();
        app.timeline.id = 7;
        app.timeline.messages = vec![json!({"id":10,"content":"poll",
            "poll":{"revision":1,"selection":1,"anonymous":false,"participants":2}})];
        let params = |n| json!({"conversation":7,"message":10,"choice":n});
        app.load_voters(params(1));
        app.load_voters(params(2));
        let first = json!({"members":[{"id":3}], "next":3});
        let _ = app.reply("get_poll_voters", params(1), first.clone());
        assert!(app.voters.members.is_empty());
        let _ = app.reply("get_poll_voters", params(2), first);
        assert_eq!(app.voters.members.len(), 1);
        let _ = app.notification(
            "poll_updated",
            json!({"conversation":7,"message":10,
            "summary":{"revision":2,"selection":0,"anonymous":false}}),
        );
        assert_eq!(app.page, Page::Chat);
        let _ = app.reply("get_poll_voters", params(2), json!({"members":[{"id":4}]}));
        assert_eq!(app.page, Page::Chat);
        assert!(app.voters.members.is_empty());
    }

    #[test]
    fn history_applies_pending_edits_to_unloaded_messages_and_quotes() {
        let mut app = App::default();
        app.timeline.id = 7;
        app.page_changes.begin(7);
        let updated =
            json!({"conversation":7,"id":10,"edited_at":2,"text":"新稿","reaction_revision":1});
        let _ = app.notification("message_updated", updated);
        let _ = app.notification(
            "message_updated",
            json!({"conversation":7,"id":10,"edited_at":1,"text":"旧稿"}),
        );
        let _ = app.notification(
            "message_updated",
            json!({"conversation":7,"id":11,"deleted":true,"text":""}),
        );
        assert!(app.timeline.messages.is_empty());
        let _ = app.reply(
            "get_messages",
            json!({"conversation":7}),
            json!({
                "messages":[
                    {"id":10,"text":"原文","reaction_revision":3,"reactions":[{"emoji":"👍"}]},
                    {"id":11,"text":"撤回前"},
                    {"id":12,"reply":{"id":10,"text":"原文"}},
                    {"id":13,"reply":{"id":11,"text":"撤回前"}}
                ]
            }),
        );
        let rows = &app.timeline.messages;
        assert_eq!(rows[0]["text"], "新稿");
        assert_eq!(rows[0]["reactions"][0]["emoji"], "👍");
        assert_eq!(rows[1]["deleted"], true);
        assert_eq!(rows[2]["reply"]["text"], "新稿");
        assert_eq!(rows[3]["reply"]["text"], "");
    }

    #[test]
    fn late_edits_and_pages_cannot_restore_stale_text_or_quotes() {
        let mut app = App::default();
        app.timeline.id = 7;
        let params = json!({"conversation":7, "message":10});
        let original = json!({"id":10,"conversation":7,"text":"原文","markdown":true});
        let page = json!({"messages":[original,{"id":11,"reply":{"id":10,"text":"原文"}}]});
        let _ = app.reply("get_messages", json!({"conversation":7}), page.clone());
        let old = json!({"id":10,"conversation":7,"text":"旧稿","edited_at":1,"markdown":true});
        let new = json!({"id":10,"conversation":7,"text":"新稿","edited_at":2,"markdown":true});
        let _ = app.notification("message_updated", new);
        let _ = app.reply("edit_message", params.clone(), old.clone());
        assert_eq!(app.timeline.messages[0]["text"], "新稿");
        assert_eq!(app.timeline.messages[1]["reply"]["text"], "新稿");
        let _ = app.incoming(original);
        assert_eq!(app.timeline.messages[0]["text"], "新稿");
        let _ = app.reply(
            "delete_message",
            params,
            json!({"id":10,"conversation":7,"deleted":true,"text":""}),
        );
        let _ = app.notification("message_updated", old);
        let _ = app.reply("get_messages", json!({"conversation":7,"before":11}), page);
        assert_eq!(app.timeline.messages[0]["deleted"], true);
        assert_eq!(app.timeline.messages[1]["reply"]["deleted"], true);
        assert_eq!(app.timeline.messages[1]["reply"]["text"], "");
        assert!(!app.timeline.markdown.contains_key(&10));
    }

    #[test]
    fn updates_keep_the_group_page_and_use_current_members() {
        use chat_client::Receipt;
        let mut app = App::default();
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        let _ = app.event(Event::Online(1));
        let _ = app.open(7, Some(10));
        let mut message = json!({"id":10,"conversation":7,"from":1,"text":"原文"});
        let _ = app.reply(
            "get_messages",
            json!({"conversation":7,"around":10}),
            json!({
                "messages":[message,{"id":11,"from":2,"reply":{"id":10,"text":"原文"}}],
                "read_positions":[{"user":1,"message":11}],
                "has_newer":true
            }),
        );
        let members = json!({"members":[{"id":2,"joined_message_id":9}]});
        let _ = app.reply("get_members", json!({"conversation":7}), members);
        let read = |conversation| json!({"conversation":conversation,"user":2,"message":10});
        let _ = app.notification("read", read(8));
        assert_eq!(
            app.timeline.receipts.status(10, true, false),
            Some(Receipt::Sent)
        );
        let _ = app.notification("read", read(7));
        assert_eq!(
            app.timeline.receipts.status(10, true, false),
            Some(Receipt::Read)
        );
        assert_eq!(app.timeline.last_read, 11);
        let _ = app.reply(
            "get_members",
            json!({"conversation":7}),
            json!({"members":[{"id":2,"joined_message_id":10}]}),
        );
        assert_eq!(
            app.timeline.receipts.status(10, true, false),
            Some(Receipt::Sent)
        );
        message["edited_at"] = 5.into();
        message["text"] = "修改".into();
        let _ = app.notification("message_updated", message.clone());
        assert_eq!(app.timeline.messages[0]["edited_at"], 5);
        assert_eq!(app.timeline.messages[1]["reply"]["text"], "修改");
        message["deleted"] = true.into();
        message["text"] = "".into();
        let _ = app.reply(
            "delete_message",
            json!({"conversation":7,"message":10}),
            message,
        );
        assert_eq!(app.timeline.messages[0]["deleted"], true);
        assert_eq!(app.timeline.messages[1]["reply"]["text"], "");
        assert_eq!(app.timeline.anchor, Some(10));
        assert!(app.timeline.has_newer && app.timeline.scrolled_up);
    }

    #[test]
    fn typing_tracks_group_members_independently() {
        let mut app = App::default();
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        let _ = app.event(Event::Online(1));
        let _ = app.open(7, None);
        let typing =
            |id| json!({"conversation":7,"user":id,"username":format!("成员{id}"),"typing":true});
        for id in 1..=4 {
            let _ = app.notification("typing", typing(id));
        }
        let _ = app.notification("typing", json!({"conversation":7,"user":2,"typing":false}));
        let _ = app.incoming(json!({"conversation":7,"from":3,"id":11}));
        assert_eq!(
            app.timeline.typing.status(true).as_deref(),
            Some("成员3、成员4正在输入…")
        );
        let _ = app.reply(
            "get_members",
            json!({"conversation":7}),
            json!({"members":[{"id":1},{"id":3}]}),
        );
        assert_eq!(
            app.timeline.typing.status(true).as_deref(),
            Some("成员3正在输入…")
        );
        let _ = app.notification("presence", json!({"user":3,"online":false}));
        assert!(!app.timeline.typing.is_active());
        let _ = app.notification("typing", typing(3));
        let _ = app.event(Event::Offline);
        let _ = app.notification("typing", typing(3));
        assert!(!app.timeline.typing.is_active());
    }

    #[test]
    fn typing_requires_a_local_text_change_and_permission() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"kind":"group"}),
            json!({"id":8,"kind":"channel","speech_role":2}),
        ];
        let _ = app.event(Event::Online(1));
        let _ = app.open(7, None);
        app.draft(Draft {
            conversation: 7,
            text: "同步".into(),
            ..Default::default()
        });
        let _ = app.update(Action::Compose("同步".into()));
        let _ = app.update(Action::Format);
        assert!(!app.timeline.typing.is_active());
        let _ = app.update(Action::Compose("修改".into()));
        assert!(app.timeline.typing.is_active());
        app.info = "消息发送失败".into();
        let _ = app.event(Event::CallFailed {
            method: "set_typing",
            reason: "提示失败".into(),
        });
        assert_eq!(app.info, "消息发送失败");
        let _ = app.update(Action::Compose(String::new()));
        assert!(!app.timeline.typing.is_active());
        let _ = app.update(Action::Compose("草稿".into()));
        let _ = app.open(8, None);
        let _ = app.update(Action::Compose("公告".into()));
        assert!(app.timeline.typing.is_active());
        app.data.conversations[1]["speech_role"] = 0.into();
        app.refresh_posting_access();
        assert!(!app.timeline.typing.is_active());
        let _ = app.update(Action::Compose("订阅者".into()));
        assert!(!app.timeline.typing.is_active());
        let _ = app.open(7, None);
        assert!(!app.timeline.typing.is_active());
        let _ = app.update(Action::Compose("继续编辑".into()));
        assert!(app.timeline.typing.is_active());
        let _ = app.reply(
            "get_conversations",
            json!({}),
            json!({"conversations":[{"id":7,"kind":"group","group_muted":true}]}),
        );
        assert!(!app.timeline.typing.is_active());
        let _ = app.update(Action::Compose("禁言".into()));
        assert!(!app.timeline.typing.is_active());
    }

    fn channel_app() -> App {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":7,"kind":"channel","username":"公告"}),
            json!({"id":8,"kind":"channel","username":"公告"}),
        ];
        app.timeline.id = 7;
        app.timeline
            .messages
            .push(json!({"id":9,"text":"公告内容"}));
        app.hits.push(json!({"conversation":7}));
        app.hits.push(json!({"conversation":8}));
        app
    }

    #[test]
    fn reconnect_closes_a_removed_channel_only_after_a_complete_refresh() {
        let mut app = channel_app();
        let _ = app.event(Event::Offline);
        let _ = app.event(Event::Online(3));
        // 第一页已收到，旧频道的历史请求在下一页到达前失败。
        app.data.refresh = Some(vec![json!({"id":8,"kind":"channel","username":"公告"})]);
        let _ = app.event(Event::CallFailed {
            method: "get_messages",
            reason: "频道已移除".into(),
        });
        assert_eq!(app.timeline.id, 7);
        let _ = app.reply(
            "get_conversations",
            json!({"before":{"id":8}}),
            json!({"conversations":[{"id":6,"kind":"direct"}]}),
        );
        assert_eq!(app.access(8), Access::Subscriber);
        assert_eq!(app.access(6), Access::Direct);
        assert_eq!(app.timeline.id, 0);
        assert!(app.timeline.messages.is_empty());
        assert_eq!(app.hits, [json!({"conversation":8})]);
    }

    #[test]
    fn removed_channel_no_longer_schedules_draft_uploads() {
        let mut app = channel_app();
        app.data.conversations[0]["speech_role"] = 2.into();
        let _ = app.update(Action::Compose("准备发布".into()));
        assert!(app.unsaved.contains(&7));
        let _ = app.notification("conversation", json!({"conversation":7,"removed":true}));
        assert!(!app.unsaved.contains(&7));
        assert!(!app.drafts.contains_key(&7));
    }

    #[test]
    fn late_unsubscribe_keeps_the_new_room_open() {
        let mut app = channel_app();
        let _ = app.reply("unsubscribe_channel", json!({"conversation":8}), json!({}));
        assert_eq!(app.page, Page::Chat);
        assert_eq!(app.timeline.id, 7);
        assert_eq!(app.hits, [json!({"conversation":7})]);
    }
}

#[cfg(test)]
mod poll_reconnect {
    use super::*;

    #[test]
    fn disconnected_poll_waits_for_fresh_posting_permissions() {
        let mut app = App {
            user: 1,
            connected: true,
            ..App::default()
        };
        let group = |muted| json!({"conversations":[{"kind":"group","id":3,"group_muted":muted}]});
        app.timeline.id = 3;
        let _ = app.reply("get_conversations", json!({}), group(false));
        let _ = app.update(Action::Show(Page::Poll));
        let _ = app.update(Action::Input(Field::Question, "几点见？".into()));
        let _ = app.update(Action::Input(Field::PollOption(0), "九点".into()));
        let _ = app.update(Action::Input(Field::PollOption(1), "十点".into()));
        let publish = Action::Post(json!({"conversation":3,"poll_options":["九点","十点"]}));
        assert!(app.permits(&publish));
        let _ = app.event(Event::Offline);
        assert!(!app.permits(&publish));
        let _ = app.event(Event::Online(1));
        assert!(!app.permits(&publish));
        let _ = app.reply("get_conversations", json!({}), group(true));
        assert!(!app.permits(&publish));
        let _ = app.reply("get_conversations", json!({}), group(false));
        assert!(app.permits(&publish));
        assert_eq!(app.page, Page::Poll);
        assert_eq!(app.form.poll.question, "几点见？");
        assert_eq!(app.form.poll.options, ["九点", "十点"]);
        let _ = app.open(4, None);
        assert!(app.form.poll.question.is_empty());
    }
}
