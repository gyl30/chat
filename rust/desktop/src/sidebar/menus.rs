//! 侧栏的弹出菜单，以及由菜单发起的分组、清空和草稿操作。
use super::*;
use crate::files::FileAction;
use crate::kit::{Entry, Popup, PopupEvent};

/// 一个菜单所属的对象。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Subject {
    Add,
    List,
    Folder(i64),
    Room(i64),
}

const PREFIX: usize = 40;

/// 与服务端的规则一致，在提交前给出 Qt 的提示。
fn valid_folder_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name != "未分组"
        && name.chars().count() <= 32
        && !name
            .chars()
            .any(|c| c == '\0' || chat_protocol::directional(c))
}

fn call(method: &'static str, params: Value) -> Action {
    Action::Call(method, params)
}

fn room_level(room: &Value, timestamp: i64) -> i64 {
    match number(&room["notification_level"]) {
        2 if !muted(room, timestamp) => 0,
        level => level,
    }
}

fn notification_entries(room: &Value, timestamp: i64) -> Vec<Entry> {
    let id = number(&room["id"]);
    let level = room_level(room, timestamp);
    let until = number(&room["mute_until"]);
    let set = |value: i64| {
        call(
            "set_notification_level",
            json!({"conversation":id,"level":value,"until":0}),
        )
    };
    let hours = |hours| Action::Sidebar(SidebarAction::Mute(id, hours));
    let (bell, quiet) = (icon!("bell"), icon!("bell-off"));
    let group = room["kind"] == "group";
    let mentions = group && level == 1;
    let mut entries = vec![Entry::new(bell, "全部通知", set(0)).checked(level != 2 && !mentions)];
    if group {
        entries.push(Entry::new(bell, "仅提及", set(1)).checked(mentions));
    }
    entries.extend([
        Entry::new(quiet, "免打扰 1 小时", hours(1)),
        Entry::new(quiet, "免打扰 8 小时", hours(8)),
        Entry::new(quiet, "永久免打扰", set(2)).checked(level == 2 && until == 0),
    ]);
    if level == 2 && until > 0 {
        let label = format!(
            "免打扰至 {}",
            crate::view::date(&room["mute_until"], "%m-%d %H:%M")
        );
        entries.push(
            Entry::plain(label, Action::Tick)
                .checked(true)
                .enabled(false),
        );
    }
    entries
}

impl App {
    pub(super) fn open_sidebar_menu(&mut self, subject: Subject, spot: Spot) -> Task<Action> {
        let subject = match subject {
            Subject::Room(_) | Subject::Folder(_) if !self.connected => Subject::List,
            other => other,
        };
        match subject {
            Subject::Room(id) => self.sidebar.current = Some(Row::Room(id)),
            Subject::Folder(id) => self.sidebar.current = Some(Row::Folder(id)),
            _ => {}
        }
        self.sidebar.outlined = false;
        let Some(entries) = self.sidebar_entries(subject) else {
            return Task::none();
        };
        let open = if subject == Subject::Add {
            Popup::below(spot, entries)
        } else {
            Popup::at_cursor(spot, entries)
        };
        let task = self.update(open);
        self.sidebar.menu = Some(subject);
        task
    }

    /// 菜单打开期间跟随数据变化；对象消失或断线后关闭。
    pub(crate) fn refresh_sidebar_menu(&mut self) {
        let Some(subject) = self.sidebar.menu else {
            return;
        };
        let entries = self.sidebar_entries(subject);
        match (&mut self.popup, entries) {
            (Some(popup), Some(entries)) => popup.replace(entries),
            _ => {
                self.popup = None;
                self.sidebar.menu = None;
            }
        }
    }

    /// 其他区域打开或关闭了菜单。
    pub(crate) fn popup_changed(&mut self, event: &PopupEvent) {
        if matches!(event, PopupEvent::Open(_) | PopupEvent::Close) {
            self.sidebar.menu = None;
        }
    }

    fn sidebar_entries(&self, subject: Subject) -> Option<Vec<Entry>> {
        match subject {
            Subject::Add => Some(self.add_entries()),
            Subject::List => Some(self.list_entries()),
            Subject::Folder(id) => self.folder_entries(id),
            Subject::Room(id) => self.room_entries(id),
        }
    }

    fn add_entries(&self) -> Vec<Entry> {
        [
            (icon!("groups"), "创建群聊", Dialog::CreateGroup),
            (icon!("user-plus"), "添加好友", Dialog::AddFriend),
            (icon!("groups"), "加入群聊", Dialog::JoinGroup),
            (icon!("search"), "发现与创建频道", Dialog::Channels),
        ]
        .map(|(icon, label, dialog)| {
            Entry::new(icon, label, Action::Show(dialog))
                .strong()
                .enabled(self.connected)
        })
        .into()
    }

    fn list_entries(&self) -> Vec<Entry> {
        let mut entries = vec![
            Entry::plain(
                "新建会话分组",
                Action::Sidebar(SidebarAction::EditFolder(0)),
            )
            .enabled(self.connected),
            Entry::plain(
                "所有会话标为已读",
                call("mark_conversations_read", json!({})),
            )
            .enabled(self.connected),
        ];
        let local = self.local_entries();
        if !local.is_empty() {
            entries.push(Entry::submenu("未显示会话的本地内容", local));
        }
        entries
    }

    /// 不在列表中的会话仍留在本机的草稿、待发消息和上传任务。
    fn local_entries(&self) -> Vec<Entry> {
        let copy = |text: &str| {
            Entry::plain(
                "复制",
                Action::Sidebar(SidebarAction::CopyText(text.into())),
            )
        };
        let mut drafts: Vec<&Draft> = self
            .drafts
            .values()
            .filter(|draft| !draft.text.is_empty() && !self.listed(draft.conversation))
            .collect();
        drafts.sort_by_key(|draft| draft.conversation);
        let mut entries = Vec::new();
        for draft in drafts {
            let delete = Action::Ask(Confirm::new(
                "删除草稿",
                "删除该会话的草稿？其他登录设备上的这份草稿也会删除，已发送的消息会保留。",
                "删除草稿",
                Action::Sidebar(SidebarAction::DeleteDraft(draft.conversation, draft.edited)),
            ));
            entries.push(Entry::submenu(
                format!(
                    "草稿 · {}",
                    chat_client::preview_prefix(&draft.text, PREFIX)
                ),
                vec![copy(&draft.text), Entry::plain("删除草稿", delete)],
            ));
        }
        for job in &self.pending {
            let room = number(&job.params["conversation"]);
            if self.listed(room) || !job.removable() {
                continue;
            }
            let info = |text: String| Entry::plain(text, Action::Tick).enabled(false);
            let mut actions = vec![info(format!("会话 #{room}"))];
            if let Some(reason) = job.failure() {
                actions.push(info(reason.into()));
                if !find(&self.data.conversations, room).is_null() {
                    actions.push(
                        Entry::plain("重新发送", Action::Retry(job.id)).enabled(self.connected),
                    );
                }
            }
            let text = job.text().map_or_else(|| job.preview(), str::to_owned);
            actions.push(copy(&text));
            actions.push(Entry::plain("删除待发消息", Action::Remove(job.id)));
            entries.push(Entry::submenu(
                chat_client::preview_prefix(&text, PREFIX),
                actions,
            ));
        }
        for job in &self.files.uploads {
            if self.listed(job.conversation) {
                continue;
            }
            let toggle = if self.files.uploading(job.id) {
                Entry::plain("暂停上传", Action::Files(FileAction::Pause(job.id)))
                    .enabled(self.connected)
            } else {
                Entry::plain("继续上传", Action::Files(FileAction::Resume(job.id)))
                    .enabled(self.can_post_to(job.conversation))
            };
            let cancel = Entry::plain("取消上传", Action::Files(FileAction::Cancel(job.id)))
                .enabled(self.connected);
            entries.push(Entry::submenu(
                format!("会话 #{} · {}", job.conversation, job.filename),
                vec![toggle, cancel],
            ));
        }
        entries
    }

    fn folder_entries(&self, id: i64) -> Option<Vec<Entry>> {
        let folders = &self.data.folders;
        if !self.connected || find(folders, id).is_null() {
            return None;
        }
        let is = |folder: Option<&Value>| folder.is_some_and(|folder| folder["id"] == id);
        let reorder = |up: bool| call("reorder_conversation_folder", json!({"folder":id,"up":up}));
        let delete = Action::Ask(Confirm::new(
            "删除分组",
            "分组内的会话将移出分组。",
            "删除",
            call("delete_conversation_folder", json!({"folder":id})),
        ));
        Some(vec![
            Entry::plain(
                "本分组标为已读",
                call("mark_conversations_read", json!({"folder":id})),
            ),
            Entry::separator(),
            Entry::submenu("会话列表", self.list_entries()),
            Entry::plain("重命名", Action::Sidebar(SidebarAction::EditFolder(id))),
            Entry::plain("上移", reorder(true)).enabled(!is(folders.first())),
            Entry::plain("下移", reorder(false)).enabled(!is(folders.last())),
            Entry::separator(),
            Entry::plain("删除分组", delete),
        ])
    }

    fn room_entries(&self, id: i64) -> Option<Vec<Entry>> {
        if !self.connected || !self.listed(id) {
            return None;
        }
        let room = find(&self.data.conversations, id);
        let pinned = room["pinned"] == true;
        let marked = room["marked_unread"] == true;
        let current = number(&room["folder"]);
        let move_to = |folder: i64| {
            call(
                "move_conversation_to_folder",
                json!({"conversation":id,"folder":folder}),
            )
        };
        let mut entries = vec![Entry::new(
            icon!("pin"),
            if pinned { "取消置顶" } else { "置顶" },
            call(
                "set_conversation_pinned",
                json!({"conversation":id,"pinned":!pinned}),
            ),
        )];
        if !self.data.folders.is_empty() {
            let folders = self.data.folders.iter().map(|folder| {
                let target = number(&folder["id"]);
                Entry::plain(string(&folder["name"]), move_to(target)).enabled(target != current)
            });
            entries.push(Entry::submenu("移动到分组", folders.collect()).icon(icon!("groups")));
            if current != 0 {
                entries.push(Entry::new(icon!("close"), "移出分组", move_to(0)));
            }
        }
        entries.extend([
            Entry::separator(),
            Entry::submenu("会话列表", self.list_entries()).icon(icon!("list")),
            Entry::submenu("通知", notification_entries(room, now())).icon(icon!("bell")),
            Entry::separator(),
        ]);
        if number(&room["unread"]) > 0 {
            entries.push(Entry::new(
                icon!("check"),
                "标为已读",
                call("mark_conversations_read", json!({"conversation":id})),
            ));
        }
        entries.extend([
            Entry::new(
                icon!("unread"),
                if marked {
                    "清除未读标记"
                } else {
                    "标记未读"
                },
                call(
                    "set_unread_mark",
                    json!({"conversation":id,"marked":!marked}),
                ),
            ),
            Entry::separator(),
            Entry::new(
                icon!("hide"),
                "隐藏会话",
                call("hide_conversation", json!({"conversation":id})),
            ),
            Entry::new(
                icon!("trash"),
                "清空聊天记录",
                Action::Sidebar(SidebarAction::ClearHistory(id)),
            )
            .danger(),
        ]);
        Some(entries)
    }

    pub(super) fn edit_folder(&mut self, folder: i64) -> Task<Action> {
        let prompt = Dialog::Prompt(Prompt {
            title: "会话分组".into(),
            label: "分组名称（最多 32 个字符）".into(),
            value: string(&find(&self.data.folders, folder)["name"]).into(),
            then: |folder, name| Action::Sidebar(SidebarAction::NameFolder(folder, name)),
            subject: folder,
        });
        self.update(Action::Show(prompt))
            .chain(operation::focus("prompt"))
            .chain(operation::select_all("prompt"))
    }

    pub(super) fn name_folder(&mut self, folder: i64, name: &str) {
        let name = name.trim();
        if !valid_folder_name(name) {
            self.fail("请输入 1–32 个字符的分组名称，「未分组」为系统保留名称。");
        } else if folder > 0 {
            self.call(
                "rename_conversation_folder",
                json!({"folder":folder,"name":name}),
            );
        } else {
            self.call("create_conversation_folder", json!({"name":name}));
        }
    }

    /// 先取得当前最后一条消息的编号，确认期间到达的新消息不会被清空。
    pub(super) fn clear_history(&mut self, room: i64) -> Task<Action> {
        if let Some(&through) = self.sidebar.clears.get(&room) {
            self.send_clear(room, through);
            return Task::none();
        }
        self.request(
            "get_messages",
            json!({"conversation":room}),
            move |result| Action::Sidebar(SidebarAction::ClearBoundary(room, result)),
        )
    }

    pub(super) fn confirm_clear(&mut self, room: i64, result: Result<Value, String>) {
        let page = match result {
            Ok(page) => page,
            Err(reason) => return self.fail(reason),
        };
        let through = items(&page["messages"])
            .last()
            .map_or(number(&page["visible_after"]), |last| number(&last["id"]));
        self.push_dialog(Dialog::Confirm(Confirm::new(
            "清空聊天记录",
            "清空会同步到你的所有设备。草稿会保留，待发送消息和上传任务会继续，完成后可能出现新消息。其他成员的记录保留。",
            "清空",
            Action::Sidebar(SidebarAction::ConfirmClear(room, through)),
        )));
    }

    pub(super) fn send_clear(&mut self, room: i64, through: i64) {
        if self.connected {
            self.sidebar.clears.insert(room, through);
            self.call(
                "clear_history",
                json!({"conversation":room,"through":through}),
            );
        }
    }

    pub(super) fn delete_draft(&mut self, room: i64, edited: i64) {
        if self.drafts.get(&room).is_some_and(|d| d.edited == edited) {
            let empty = Draft {
                conversation: room,
                edited: now().max(edited + 1),
                ..Draft::default()
            };
            self.drafts.insert(room, empty.clone());
            self.submit(Command::Save(empty));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn online() -> App {
        App {
            connected: true,
            ..App::default()
        }
    }

    fn labels(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(Entry::label).collect()
    }

    #[test]
    fn room_menu_follows_the_state_and_closes_with_the_room() {
        let mut app = online();
        app.data.folders = vec![json!({"id":4,"name":"工作"})];
        app.data.conversations =
            vec![json!({"id":9,"kind":"group","pinned":true,"unread":3,"folder":4})];
        let entries = app.room_entries(9).unwrap();
        assert_eq!(
            labels(&entries),
            [
                "取消置顶",
                "移动到分组",
                "移出分组",
                "",
                "会话列表",
                "通知",
                "",
                "标为已读",
                "标记未读",
                "",
                "隐藏会话",
                "清空聊天记录"
            ]
        );
        let spot = Spot {
            bounds: iced::Rectangle::default(),
            cursor: iced::Point::ORIGIN,
        };
        let _ = app.open_sidebar_menu(Subject::Room(9), spot);
        assert!(app.popup.is_some());
        app.data.conversations[0]["unread"] = 0.into();
        app.refresh_sidebar_menu();
        assert!(app.popup.is_some());
        app.data.conversations[0]["hidden"] = true.into();
        app.refresh_sidebar_menu();
        assert!(app.popup.is_none());
        app.connected = false;
        let _ = app.open_sidebar_menu(Subject::Room(9), spot);
        assert_eq!(app.sidebar.menu, Some(Subject::List));
    }

    #[test]
    fn expired_mutes_count_as_all_notifications() {
        let room = json!({"id":1,"kind":"direct","notification_level":2,"mute_until":50});
        assert_eq!(room_level(&room, 49), 2);
        assert_eq!(room_level(&room, 50), 0);
        assert_eq!(notification_entries(&room, 49).len(), 5);
        assert_eq!(notification_entries(&room, 50).len(), 4);
    }

    #[test]
    fn content_of_unlisted_rooms_stays_reachable() {
        let mut app = online();
        app.data.conversations = vec![json!({"id":1}), json!({"id":2,"hidden":true})];
        for id in [1, 2, 3] {
            let text = format!("草稿{id}");
            app.drafts.insert(
                id,
                Draft {
                    conversation: id,
                    text,
                    edited: 5,
                    ..Draft::default()
                },
            );
        }
        assert_eq!(
            labels(&app.local_entries()),
            ["草稿 · 草稿2", "草稿 · 草稿3"]
        );
        app.delete_draft(3, 4);
        assert_eq!(app.drafts[&3].text, "草稿3");
        app.delete_draft(3, 5);
        assert_eq!(labels(&app.local_entries()), ["草稿 · 草稿2"]);
    }

    #[test]
    fn folder_names_follow_the_server_rules() {
        assert!(valid_folder_name("工作"));
        assert!(valid_folder_name(&"字".repeat(32)));
        for name in ["", "未分组", "a\0b", "a\u{202e}b", &"字".repeat(33)] {
            assert!(!valid_folder_name(name), "{name:?}");
        }
    }

    #[test]
    fn clearing_uses_the_boundary_and_repeats_it_until_confirmed() {
        let mut app = online();
        app.confirm_clear(
            7,
            Ok(json!({"messages":[{"id":3},{"id":8}],"visible_after":1})),
        );
        let Some(Dialog::Confirm(confirm)) = app.dialog().cloned() else {
            panic!("没有确认框")
        };
        assert!(matches!(
            *confirm.then,
            Action::Sidebar(SidebarAction::ConfirmClear(7, 8))
        ));
        app.send_clear(7, 8);
        assert_eq!(app.sidebar.clears.get(&7), Some(&8));
        let _ = app.sidebar_event(&Event::Reply {
            method: "clear_history",
            params: json!({"conversation":7}),
            result: Value::Null,
        });
        assert!(app.sidebar.clears.is_empty());
    }
}
