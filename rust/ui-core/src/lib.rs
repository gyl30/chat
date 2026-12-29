//! 面向不同事件循环的聊天客户端。每个窗口拥有自己的会话，不阻塞 UI 线程。
mod activity;
mod drafts;
mod events;
mod model;
mod pictures;
mod sidebar;
pub use sidebar::SidebarRow;
mod reading;
#[cfg(test)]
mod test_support;
mod tools;
pub use chat_client::Receipt;
pub use chat_theme as theme;
pub use chat_ui_media::desktop::{ActivationToken, ClosePolicy, WindowAction};
pub use chat_ui_media::scale::UiScale;
pub use chat_ui_media::thumbnails::{SIZE as PICTURE_SIZE, Status as PictureStatus, Thumbnail};
pub use model::{Action, Channel, Message, PinBar, Room, State};
pub use pictures::NativePictures;
pub use tools::image_pixels;
pub use tools::{Sketch, ToolKind, ToolPage, ToolRow};

use activity::Activity;
use chat_client::Posting;
use chat_client::{Client, Command, Event, Readers, channel::ChannelPage};
use chat_ui_media::picture_files::PictureFiles;
use serde_json::{Value, json};
use std::time::Instant;
use tokio_stream::wrappers::ReceiverStream;

struct Session {
    client: Client,
    events: ReceiverStream<Event>,
    pictures: PictureFiles,
}

impl Session {
    fn new(client: Client, events: ReceiverStream<Event>) -> Self {
        Self {
            pictures: PictureFiles::new(client.directory()),
            client,
            events,
        }
    }
}

#[derive(Default)]
pub struct Chat {
    state: State,
    desktop: chat_ui_media::desktop::Desktop,
    session: Option<Session>,
    remember_login: bool,
    /// 服务端返回的会话，与 `state.rooms` 逐项对应。
    conversations: Vec<Value>,
    refreshing: Option<Vec<Value>>,
    blocked: std::collections::HashSet<i64>,
    unmute_at: Option<Instant>,
    refresh_again: bool,
    sidebar: sidebar::Sidebar,
    room_filter: chat_client::RoomFilter,
    presence: chat_client::Presence,
    typing: chat_client::Typing,
    receipts: chat_client::Receipts,
    page_changes: chat_client::PageChanges,
    query: String,
    cursor: i64,
    creating: bool,
    seen: i64,
    reading: reading::Reading,
    pictures: pictures::Pictures,
    drafts: drafts::Drafts,
    tools: tools::Navigator,
    downloads: chat_ui_media::downloads::Downloads,
    notices: chat_ui_media::notifications::Notices,
    clipboard: chat_ui_media::clipboard::Owner,
    folders: Vec<(i64, String)>,
    uploads: Vec<chat_client::Upload>,
    outbox: Vec<chat_client::Pending>,
}

impl Chat {
    pub fn close_policy(&self) -> ClosePolicy {
        self.desktop.close_policy()
    }

    pub fn window_hidden(&self) -> bool {
        self.desktop.hidden()
    }

    pub fn window_action(&mut self) -> Option<WindowAction> {
        self.desktop.poll(self.state.user != 0, &self.notices)
    }

    pub fn new() -> Self {
        Self::at(
            std::env::args()
                .nth(1)
                .unwrap_or_else(chat_ui_media::preferences::default_server),
        )
        .with_login_history()
    }

    fn with_login_history(mut self) -> Self {
        self.remember_login = true;
        self.state.recent_accounts = chat_ui_media::preferences::recent_accounts();
        self.state.username = self
            .state
            .recent_accounts
            .first()
            .cloned()
            .unwrap_or_default();
        self
    }

    /// 显式指定服务地址的会话不读取或写入桌面登录历史。
    pub fn at(server: String) -> Self {
        Self {
            state: State {
                background: chat_ui_media::preferences::load("background.json").unwrap_or_default(),
                server,
                reduce_motion: chat_ui_media::preferences::load("reduce_motion.json")
                    .unwrap_or_default(),
                control_enter: chat_ui_media::preferences::load("control_enter.json")
                    .unwrap_or_default(),
                read_only_hint: "请选择会话".into(),
                ..State::default()
            },
            ..Self::default()
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    fn error(&mut self, reason: impl Into<String>) -> bool {
        self.state.notice = reason.into();
        false
    }

    fn submit(&mut self, command: Command) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        match session.client.submit(command) {
            Ok(()) => true,
            Err(reason) => self.error(reason),
        }
    }

    fn call(&mut self, method: &'static str, params: Value) -> bool {
        self.submit(Command::Call(method, params))
    }

    fn try_send_typing(&self, command: Option<Command>) {
        if let (Some(session), Some(command)) = (&self.session, command) {
            let _ = session.client.submit(command);
        }
    }

    fn stop_typing(&mut self) {
        let command = self.typing.stop();
        self.try_send_typing(command);
    }

    fn sync_subtitle(&mut self) {
        let room = self.state.rooms.iter().find(|r| r.id == self.state.active);
        self.state.subtitle = room
            .map(|r| {
                self.typing
                    .status(r.readers == Readers::Group)
                    .unwrap_or_else(|| r.subtitle.clone())
            })
            .unwrap_or_default();
    }

    fn tick_typing(&mut self, now: Instant) -> bool {
        if !self.typing.is_active() {
            return false;
        }
        let command = self.typing.idle(now);
        self.try_send_typing(command);
        let changed = self.typing.expire(now);
        if changed {
            self.sync_subtitle();
        }
        changed
    }

    pub fn dispatch(&mut self, action: Action) -> bool {
        use Action::*;
        if matches!(
            action,
            Viewport { .. } | Seen { .. } | Edit { .. } | ToolInput { .. } | ToolStroke { .. }
        ) {
            return self.apply(action);
        }
        let accepted = self.apply(action);
        self.sync_reply_preview();
        accepted
    }

    fn apply(&mut self, action: Action) -> bool {
        use Action::*;
        let id = self.state.active;
        match action {
            Tools
                if self.state.user != 0
                    && self.state.online
                    && self.state.tools.title.is_empty() =>
            {
                self.stop_typing();
                self.save_drafts(true);
                self.tool_menu();
                return true;
            }
            ToolBack { generation }
            | ToolClose { generation }
            | ToolClick { generation, .. }
            | ToolZoom { generation, .. }
            | ToolStroke { generation, .. }
            | ToolInput { generation, .. } => {
                return self.tool_action(generation, action);
            }
            Logout => self.close_tools(),
            _ if !self.state.tools.title.is_empty() => return false,
            _ => {}
        }
        match action {
            FilterRooms { query } if self.state.user != 0 => {
                self.filter_rooms(query, self.search_scope());
                return true;
            }
            Edit { id, text } => {
                let changed = self.edit(id, text);
                if changed && self.state.online {
                    let command =
                        self.typing
                            .edit(id, !self.state.draft.is_empty(), Instant::now());
                    self.try_send_typing(command);
                }
                return changed;
            }
            Seen { id, message } => return self.seen(id, message),
            Viewport {
                id,
                top,
                offset,
                bottom,
            } => {
                self.record_viewport(id, top, offset, bottom);
                return false;
            }
            _ => self.state.notice.clear(),
        }
        match action {
            Dismiss => true,
            Login {
                server,
                username,
                password,
                confirmation,
            } if self.session.is_none() => {
                if let Some(confirm) = &confirmation
                    && let Err(reason) =
                        chat_client::validate_registration(&username, &password, confirm)
                {
                    return self.error(reason);
                }
                self.state.server = server.trim().into();
                self.state.username = username.trim().into();
                let login = chat_client::Login {
                    server: self.state.server.clone(),
                    username: self.state.username.clone(),
                    password,
                    register: confirmation.is_some(),
                };
                match Client::connect(login) {
                    Ok((client, events)) => {
                        self.session = Some(Session::new(client, events));
                        self.state.connecting = true;
                        true
                    }
                    Err(e) => self.error(e),
                }
            }
            Login { .. } => false,
            Logout => {
                self.stop_typing();
                self.save_drafts(true);
                self.submit(Command::Logout)
            }
            _ if self.state.user == 0 => false,
            Send { text } => self.send_text(text),
            Markdown if id > 0 && self.state.writable => {
                self.drafts.edit(id, |d| d.markdown = !d.markdown);
                self.state.markdown = self.drafts.get(id).is_some_and(|d| d.markdown);
                true
            }
            QuickReply { message }
                if self.state.selected.is_empty()
                    && self
                        .state
                        .messages
                        .iter()
                        .any(|m| m.id == message && m.quick_reply) =>
            {
                self.apply(ReplyTo { message })
            }
            ReplyTo { message }
                if id > 0
                    && self.state.writable
                    && (message == 0
                        || self.state.messages.iter().any(|m| {
                            m.id == message && m.revision != chat_client::MessageRevision::Deleted
                        })) =>
            {
                self.drafts.edit(id, |d| d.reply_to = message);
                true
            }
            Escape if id > 0 => {
                if !self.state.selected.is_empty() {
                    self.state.selected.clear();
                } else if self.drafts.get(id).is_some_and(|d| d.reply_to > 0) {
                    self.drafts.edit(id, |d| d.reply_to = 0);
                } else {
                    self.set_active(0);
                }
                true
            }
            SearchKey { key } if key == "escape" => {
                if self.search_scope().is_some() {
                    self.sidebar_key("all")
                } else {
                    self.dispatch(Escape)
                }
            }
            SelectMessage { message, extend } => self.select_message(message, extend),
            _ if !self.state.online => self.error("正在重连，请稍后重试"),
            EditLast => self.edit_last(),
            Capture => self.capture_screen(),
            PastePicture => self.paste_picture(),
            MessageMenu { message } if message < 0 => {
                self.stop_typing();
                self.save_drafts(true);
                self.queue();
                true
            }
            MessageMenu { message } => self.message_menu(message),
            OpenPicture { message } => self.open_picture(message),
            SelectionMenu => self.selection_menu(),
            Search | Attach | Emoji | Mention | Insert { .. } => self.quick_tool(action),
            Refresh => {
                self.call("get_presence", json!({}));
                self.refresh();
                true
            }
            ReviewLink { id, index } => {
                let Some(url) = self
                    .state
                    .messages
                    .iter()
                    .find(|m| m.id == id)
                    .and_then(|m| m.rich.links.get(index))
                    .cloned()
                else {
                    return false;
                };
                self.stop_typing();
                self.save_drafts(true);
                self.review_link(url);
                true
            }
            Sidebar { key } => self.sidebar_action(&key),
            SearchKey { key } => self.sidebar_key(&key),
            DropRoom { id, target } => self
                .state
                .drop_folder(&target)
                .is_some_and(|folder| self.dispatch(MoveRoom { id, folder })),
            MoveRoom { id, folder }
                if self
                    .state
                    .rooms
                    .iter()
                    .any(|room| room.id == id && !room.hidden && room.folder != folder)
                    && (folder == 0 || self.folders.iter().any(|(fid, _)| *fid == folder)) =>
            {
                self.call(
                    "move_conversation_to_folder",
                    json!({"conversation":id,"folder":folder}),
                )
            }
            Open { id } => self.select_room(id),
            Adjacent { previous } => {
                let ids = self
                    .state
                    .sidebar
                    .iter()
                    .filter(|room| room.id > 0)
                    .map(|room| room.id);
                let next = chat_client::adjacent_conversation(ids, id, previous);
                next.is_some_and(|next| self.select_room(next))
            }
            History => self.page(false),
            Newer => self.page(true),
            Latest => self.latest(),
            GoBack => self.go_back(),
            Unpin { message }
                if self
                    .state
                    .pin
                    .as_ref()
                    .is_some_and(|pin| pin.can_unpin && pin.message == message) =>
            {
                self.call("unpin_group_message", json!({"conversation":id}))
            }
            Locate { id, message } => self.locate(id, message),
            Discover { query } => {
                self.query = query.trim().into();
                self.cursor = 0;
                self.state.more_channels = false;
                self.state.channels.clear();
                self.discover()
            }
            MoreChannels if self.cursor > 0 => self.discover(),
            Create { title } if !self.creating => {
                let title = title.trim();
                if title.is_empty() || title.len() > 256 {
                    return self.error("请填写不超过 256 字节的频道名称");
                }
                self.creating = self.call("create_channel", json!({"title":title}));
                self.creating
            }
            Subscribe { id } if id > 0 => {
                self.call("subscribe_channel", json!({"conversation":id}))
            }
            Unsubscribe if self.state.channel && !self.state.owner => {
                self.call("unsubscribe_channel", json!({"conversation":id}))
            }
            DeleteChannel if self.state.owner => {
                self.call("delete_channel", json!({"conversation":id}))
            }
            _ => false,
        }
    }

    fn discover(&mut self) -> bool {
        let mut params = json!({"query":self.query});
        if self.cursor > 0 {
            params["before"] = self.cursor.into();
        }
        self.call("list_channels", params)
    }

    fn refresh(&mut self) {
        if self.refreshing.is_some() {
            self.refresh_again = true;
        } else if self.call("get_conversations", json!({"include_hidden":true})) {
            self.refreshing = Some(Vec::new());
        }
    }

    fn set_active(&mut self, id: i64) {
        if self.state.active != id {
            self.close_tools();
            self.stop_typing();
            self.typing.clear();
            self.save_drafts(true);
            self.state.draft = self.drafts.text(id).into();
            self.state.markdown = self.drafts.get(id).is_some_and(|d| d.markdown);
            self.state.selected.clear();
            self.seen = 0;
            self.receipts = Default::default();
            self.page_changes.clear();
            self.state.messages.clear();
            self.reset_reading();
        }
        if id > 0 {
            self.page_changes.begin(id);
        }
        self.state.active = id;
        self.sync_sending();
        self.sync_room();
    }

    fn sync_room(&mut self) {
        let id = self.state.active;
        let room = self.state.rooms.iter().find(|r| r.id == id);
        self.state.initial = room.map(|r| r.initial.clone()).unwrap_or_default();
        self.state.avatar_index = room.map(|r| r.avatar_index).unwrap_or_default();
        self.state.title = room.map(|r| r.title.clone()).unwrap_or_default();
        self.state.channel = room.is_some_and(|r| r.channel);
        self.state.owner = room.is_some_and(|r| r.owner);
        self.state.pin = room.and_then(|r| {
            let pin = r.pinned_message.as_ref()?;
            let author = self
                .sidebar
                .contact_title(pin.sender)
                .unwrap_or(&pin.author);
            Some(PinBar {
                message: pin.id,
                summary: chat_client::pinned_summary(author, &pin.text),
                can_unpin: r.manager,
            })
        });
        let posting = room.map(|r| r.posting).unwrap_or_default();
        self.state.writable = posting.writable();
        self.unmute_at = match posting {
            Posting::MutedUntil(end) if !self.state.writable => Some(end),
            _ => None,
        };
        self.state.read_only_hint = if self.state.writable {
            ""
        } else if id == 0 {
            "请选择会话"
        } else if self.state.channel {
            "已订阅 · 仅频道所有者可发布"
        } else if posting == Posting::Blocked {
            "已拉黑对方，取消拉黑后可发送消息"
        } else if room.is_some() {
            "当前已被禁言，暂时无法发送消息"
        } else {
            "正在加载会话…"
        }
        .into();
        if !self.state.writable {
            self.typing.cancel_local();
        }
        let readers = room.map(|r| r.readers).unwrap_or_default();
        self.sync_subtitle();
        self.refresh_tool_menu();
        if self.receipts.readers() != readers {
            self.receipts.set_readers(readers);
            self.sync_receipts();
            self.refresh_members();
        }
    }

    fn refresh_members(&mut self) {
        if self.receipts.readers() == Readers::Group {
            self.call("get_members", json!({"conversation":self.state.active}));
        }
    }

    fn sync_receipts(&mut self) {
        for message in &mut self.state.messages {
            message.update_receipt(&self.receipts);
        }
    }

    fn seen(&mut self, id: i64, message: i64) -> bool {
        // 界面上最后可见的是待发送气泡时，已送达的消息都在它之前。
        let message = if message < 0 {
            self.state.messages.last().map_or(0, |m| m.id)
        } else {
            message
        };
        if self.desktop.hidden()
            || !self.state.online
            || id == 0
            || id != self.state.active
            || message <= self.seen
            || self.reading.opening()
            || self
                .state
                .messages
                .binary_search_by_key(&message, |m| m.id)
                .is_err()
        {
            return false;
        }
        if !self.call("mark_read", json!({"conversation":id,"message":message})) {
            return false;
        }
        self.seen = message;
        self.notices.discard_through(id, message);
        true
    }

    fn select_room(&mut self, id: i64) -> bool {
        if !self.open(id) {
            return false;
        }
        if self
            .state
            .rooms
            .iter()
            .any(|r| r.id == id && r.marked_unread)
        {
            self.call(
                "set_unread_mark",
                json!({"conversation":id, "marked":false}),
            );
        }
        true
    }

    /// 每帧限制事件数，避免消息高峰占满 UI 线程。
    pub fn poll(&mut self) -> bool {
        self.save_drafts(false);
        let now = Instant::now();
        let mut changed = self.tick_typing(now);
        if self.unmute_at.is_some_and(|end| end <= now) {
            self.sync_room();
            changed = true;
        }
        for _ in 0..64 {
            let Some(session) = &mut self.session else {
                break;
            };
            let Ok(event) = session.events.as_mut().try_recv() else {
                break;
            };
            self.event(event);
            changed = true;
        }
        self.flush_notifications();
        changed |= self.poll_search(now);
        changed |= self.poll_downloads();
        changed |= self.poll_pictures();
        changed |= self.poll_tools();
        if changed {
            self.sync_reply_preview();
        }
        changed
    }
}
