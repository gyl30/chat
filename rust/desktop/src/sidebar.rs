//! 侧栏：标题栏、主菜单、申请、会话列表和搜索。
use chat_ui_media::preferences::folder_file;
mod drawer;
pub(crate) mod excerpt;
mod list;
mod menus;
mod requests;
mod reveal;
mod search;

use super::*;
use crate::kit::{Look, Size, Spot, icon, press};
use crate::view::{Ui, margins, rgb};
pub(crate) use drawer::DRAWER;
use iced::{
    Center, Fill, Padding, border,
    keyboard::key::Named,
    widget::{Column, column, container, mouse_area, opaque, row, space, stack},
};
use list::Row;
use menus::Subject;
pub(crate) use reveal::reveal;
use search::{Search, Target};

pub(crate) const FIELD: &str = "quick-search";
const ROOMS: &str = "rooms";
const RESULTS: &str = "results";
const LIST: &str = "sidebar-list";

#[derive(Default)]
pub(crate) struct Sidebar {
    pub(crate) search: Search,
    /// 搜索框持有键盘焦点。
    typing: bool,
    /// 方向键或右键选中的行，没有时为打开的会话。
    current: Option<Row>,
    /// 刚用键盘进入列表，当前行只画焦点框。
    outlined: bool,
    drag: Option<i64>,
    collapsed: BTreeSet<i64>,
    drawer: kit::Fade,
    /// 打开的菜单属于哪一行，数据变化时据此更新。
    menu: Option<Subject>,
    /// 已发出但没有收到确认的清空请求，值是清空到哪条消息。
    clears: HashMap<i64, i64>,
    /// 自己的昵称。
    pub nickname: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

#[derive(Clone, Debug)]
pub(crate) enum SidebarAction {
    Drawer(bool),
    /// 关闭主菜单并执行所选操作。
    Leave(Box<Action>),
    Typing(bool),
    Query(String),
    /// 搜索框中的回车，打开第一个结果。
    Submit,
    /// 方向键，参数为是否向上。
    Arrow(bool),
    Focused(bool),
    Step(Step),
    Activate,
    Choose(Target),
    Search(Instant),
    Loaded(Instant, Result<Value, String>),
    ScrolledToEnd(bool),
    LeaveScope,
    ToggleFolder(i64),
    Avatar(i64),
    Drag(i64),
    Drop(i64),
    Menu(Subject, Spot),
    EditFolder(i64),
    NameFolder(i64, String),
    Mute(i64, u8),
    ClearHistory(i64),
    ClearBoundary(i64, Result<Value, String>),
    ConfirmClear(i64, i64),
    DeleteDraft(i64, i64),
    CopyText(String),
}

pub fn muted(room: &Value, now: i64) -> bool {
    let until = number(&room["mute_until"]);
    room["notification_level"] == 2 && (until == 0 || until > now)
}

fn unread_badges(room: &Value) -> (bool, String) {
    let count = number(&room["unread"]);
    (
        count > 0 && room["unread_mention"] == true,
        chat_theme::conversation::unread_label(count, room["marked_unread"] == true),
    )
}

fn folder_unread(rooms: &[&Value], now: i64) -> i64 {
    rooms
        .iter()
        .filter(|c| !muted(c, now) && c["hidden"] != true)
        .map(|c| number(&c["unread"]).max(0))
        .fold(0, i64::saturating_add)
}

pub fn shortcut(key: &keyboard::Key, modifiers: keyboard::Modifiers) -> Option<bool> {
    use keyboard::{Key::Named, Modifiers, key::Named::*};
    match key {
        Named(Tab) if modifiers == Modifiers::CTRL => Some(false),
        Named(Tab) if modifiers == Modifiers::CTRL | Modifiers::SHIFT => Some(true),
        Named(ArrowDown) if modifiers == Modifiers::ALT => Some(false),
        Named(ArrowUp) if modifiers == Modifiers::ALT => Some(true),
        _ => None,
    }
}

/// 列表持有焦点时处理的按键。
fn list_key(key: Named) -> Option<Action> {
    Some(Action::Sidebar(match key {
        Named::ArrowUp => SidebarAction::Step(Step::Up),
        Named::ArrowDown => SidebarAction::Step(Step::Down),
        Named::PageUp => SidebarAction::Step(Step::PageUp),
        Named::PageDown => SidebarAction::Step(Step::PageDown),
        Named::Home => SidebarAction::Step(Step::First),
        Named::End => SidebarAction::Step(Step::Last),
        Named::Enter => SidebarAction::Activate,
        _ => return None,
    }))
}

impl App {
    pub(crate) fn sidebar_update(&mut self, action: SidebarAction) -> Task<Action> {
        match action {
            SidebarAction::Drawer(open) => return self.open_drawer(open),
            SidebarAction::Leave(action) => {
                return Task::batch([self.open_drawer(false), self.update(*action)]);
            }
            SidebarAction::Typing(typing) => self.sidebar.typing = typing,
            SidebarAction::Query(query) => {
                self.sidebar.search.query = query;
                return self.restart_search();
            }
            SidebarAction::Submit => return self.open_first_result(),
            SidebarAction::Arrow(up) => {
                if self.sidebar.drawer_open() {
                    return self.move_focus(up);
                }
                if self.sidebar.typing && !up && self.sidebar.search.active() {
                    return self.enter_results();
                }
            }
            SidebarAction::Focused(focused) => self.list_focused(focused),
            SidebarAction::Step(step) => {
                return if self.sidebar.search.active() {
                    self.step_result(step)
                } else {
                    self.step_room(step)
                };
            }
            SidebarAction::Activate => return self.activate_current(),
            SidebarAction::Choose(target) => return self.choose_result(target),
            SidebarAction::Search(started) => return self.search_started(started),
            SidebarAction::Loaded(started, result) => return self.search_loaded(started, result),
            SidebarAction::ScrolledToEnd(true) => return self.search_more(),
            SidebarAction::ScrolledToEnd(false) => {}
            SidebarAction::LeaveScope => {
                self.sidebar.search.scope = None;
                return self.restart_search();
            }
            SidebarAction::ToggleFolder(folder) => {
                self.sidebar.current = Some(Row::Folder(folder));
                self.toggle_folder(folder);
            }
            SidebarAction::Avatar(room) => return self.open_from_avatar(room),
            SidebarAction::Drag(room) => self.sidebar.drag = Some(room),
            SidebarAction::Drop(folder) => self.drop_room(folder),
            SidebarAction::Menu(subject, spot) => return self.open_sidebar_menu(subject, spot),
            SidebarAction::EditFolder(folder) => return self.edit_folder(folder),
            SidebarAction::NameFolder(folder, name) => self.name_folder(folder, &name),
            SidebarAction::Mute(room, hours) => {
                let until = now() + i64::from(hours) * 3_600_000;
                self.call(
                    "set_notification_level",
                    json!({"conversation":room,"level":2,"until":until}),
                );
            }
            SidebarAction::ClearHistory(room) => return self.clear_history(room),
            SidebarAction::ClearBoundary(room, result) => self.confirm_clear(room, result),
            SidebarAction::ConfirmClear(room, through) => self.send_clear(room, through),
            SidebarAction::DeleteDraft(room, edited) => self.delete_draft(room, edited),
            SidebarAction::CopyText(text) => return iced::clipboard::write(text),
        }
        Task::none()
    }

    /// 服务端事件对侧栏自身状态的影响。
    pub(crate) fn sidebar_event(&mut self, event: &Event) -> Task<Action> {
        match event {
            Event::Conversations(_) => {
                self.sidebar.current = None;
                self.sidebar.outlined = false;
            }
            Event::Reply {
                method: "clear_history",
                params,
                ..
            } => {
                self.sidebar.clears.remove(&number(&params["conversation"]));
            }
            Event::Reply {
                method: "get_user_profile",
                result,
                ..
            } if result["id"] == self.user => {
                self.sidebar.nickname = string(&result["nickname"]).into();
            }
            Event::Reply {
                method: "set_user_profile",
                params,
                ..
            } => self.sidebar.nickname = string(&params["nickname"]).into(),
            _ => {}
        }
        self.refresh_sidebar_menu();
        if self.sidebar.search.observe(event) {
            self.restart_search()
        } else {
            Task::none()
        }
    }

    /// 在打开的会话中搜索，或回到全局搜索。
    pub(crate) fn find_messages(&mut self, scoped: bool) -> Task<Action> {
        let room = self.timeline.id;
        if !self.connected || (scoped && room <= 0) {
            return Task::none();
        }
        let search = &mut self.sidebar.search;
        let task = if scoped {
            search.scope = Some(room);
            search.query.clear();
            self.restart_search()
        } else if search.scope.take().is_some() {
            self.restart_search()
        } else {
            Task::none()
        };
        Task::batch([
            task,
            operation::focus(FIELD).chain(operation::select_all(FIELD)),
        ])
    }

    /// Esc 依次取消拖动、关闭主菜单、清除搜索内容和搜索范围。
    pub(crate) fn escape_sidebar(&mut self) -> Option<Task<Action>> {
        if self.sidebar.drag.take().is_some() {
            return Some(Task::none());
        }
        if self.sidebar.drawer_open() {
            return Some(self.open_drawer(false));
        }
        let search = &mut self.sidebar.search;
        if !self.sidebar.typing || !self.dialogs.is_empty() || !search.active() {
            return None;
        }
        if search.query.is_empty() {
            search.scope = None;
        } else {
            search.query.clear();
        }
        Some(self.restart_search())
    }

    pub(crate) fn cancel_room_drag(&mut self) {
        self.sidebar.drag = None;
    }

    pub fn header_height(&self) -> f32 {
        let bar = &self.skin().metrics.sidebar;
        f32::from(bar.header_height())
    }

    pub fn sidebar(&self) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let bar = &kit.metrics().sidebar;
        let menu = kit.tool(
            icon!("menu"),
            bar.menu_button,
            kit.metrics().icon.toolbar,
            Look::Navigation,
            "主菜单",
            Some(Action::Sidebar(SidebarAction::Drawer(true))),
        );
        let field = kit.search("搜索", &self.sidebar.search.query, |field| {
            field
                .id(FIELD)
                .on_input(|query| Action::Sidebar(SidebarAction::Query(query)))
                .on_submit(Action::Sidebar(SidebarAction::Submit))
        });
        let field = kit::watch_field(field, |typing| {
            Action::Sidebar(SidebarAction::Typing(typing))
        });
        let remainder = bar.menu_button.saturating_sub(kit.field_height()) % 2;
        let field = container(field).padding(Padding::ZERO.bottom(f32::from(remainder)));
        let top = row![menu, field, self.add_button()]
            .padding(margins(bar.header_margins))
            .spacing(f32::from(bar.header_spacing))
            .align_y(Center);
        let body = if self.sidebar.search.active() {
            self.search_results()
        } else {
            self.room_list()
        };
        container(column![self.header(top), self.request_rows(), body])
            .width(f32::from(bar.width))
            .height(Fill)
            .style(move |_| container::background(rgb(c.chat_sidebar)))
            .into()
    }

    fn add_button(&self) -> Ui<'_> {
        let kit = self.kit();
        let glyph = kit.quiet_glyph(icon!("plus"), kit.metrics().icon.toolbar);
        let open = self.sidebar.menu == Some(Subject::Add) && self.popup.is_some();
        let button = press(container(glyph).center(f32::from(kit.metrics().sidebar.add_button)))
            .on_press_at(|spot| Action::Sidebar(SidebarAction::Menu(Subject::Add, spot)))
            .paint(move |status, focused| {
                let status = if open { kit::Status::Pressed } else { status };
                kit.face(Look::Navigation, status, focused)
            });
        kit.tooltip(button, "创建或添加")
    }

    /// 滚动内容外面的键盘区域，搜索结果和会话列表共用。
    fn list_area<'a>(&self, content: impl Into<Ui<'a>>) -> Ui<'a> {
        kit::key_area(
            content,
            LIST,
            |focused| Action::Sidebar(SidebarAction::Focused(focused)),
            list_key,
        )
    }

    /// 一页能显示的行数，用于翻页键。
    fn page_rows(&self, height: f32) -> usize {
        ((self.window.height - self.header_height()) / height).max(1.) as usize
    }
}

/// 移动后的行号。没有当前行时进入第一行。
fn stepped(from: Option<usize>, count: usize, step: Step, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(at) = from else {
        return Some(if step == Step::Last { last } else { 0 });
    };
    Some(match step {
        Step::Up => at.saturating_sub(1),
        Step::Down => (at + 1).min(last),
        Step::PageUp => at.saturating_sub(page),
        Step::PageDown => (at + page).min(last),
        Step::First => 0,
        Step::Last => last,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_moves_only_listed_rooms_and_can_be_cancelled() {
        let mut app = App::default();
        app.data.folders = vec![json!({"id":1})];
        app.data.conversations = vec![json!({"id":2,"kind":"group"})];
        let drag = |app: &mut App| {
            let _ = app.update(Action::Sidebar(SidebarAction::Drag(2)));
            assert_eq!(app.sidebar.drag, Some(2));
        };
        for cancel in [Action::Focus(false), Action::Escape, Action::CancelDrag] {
            drag(&mut app);
            let _ = app.update(cancel);
            assert_eq!(app.sidebar.drag, None);
        }
        drag(&mut app);
        let _ = app.update(Action::Sidebar(SidebarAction::Drop(1)));
        assert_eq!((app.sidebar.drag, app.timeline.id), (None, 0));
    }

    #[test]
    fn arrow_keys_walk_folders_and_rooms_without_opening_them() {
        let mut app = App::default();
        app.data.folders = vec![json!({"id":1})];
        app.data.conversations = vec![json!({"id":2,"folder":1}), json!({"id":3})];
        app.timeline.id = 3;
        for expected in [Row::Room(2), Row::Folder(1), Row::Folder(1)] {
            let _ = app.update(Action::Sidebar(SidebarAction::Step(Step::Up)));
            assert_eq!(app.sidebar.current, Some(expected));
        }
        assert_eq!(app.timeline.id, 3);
        let _ = app.update(Action::Sidebar(SidebarAction::Step(Step::Down)));
        let _ = app.update(Action::Sidebar(SidebarAction::Activate));
        assert_eq!((app.timeline.id, app.sidebar.current), (2, None));
        assert_eq!(stepped(None, 3, Step::Last, 5), Some(2));
        assert_eq!(stepped(Some(1), 9, Step::PageDown, 5), Some(6));
        assert_eq!(stepped(None, 0, Step::Down, 5), None);
    }

    #[test]
    fn the_drawer_closes_with_every_choice() {
        let mut app = App::default();
        let _ = app.update(Action::Sidebar(SidebarAction::Drawer(true)));
        assert!(app.sidebar.drawer_open());
        let _ = app.update(Action::Escape);
        assert!(!app.sidebar.drawer_open());
        let _ = app.update(Action::Sidebar(SidebarAction::Drawer(true)));
        let choice = Box::new(Action::Show(Dialog::Friends));
        let _ = app.update(Action::Sidebar(SidebarAction::Leave(choice)));
        assert!(!app.sidebar.drawer_open());
        assert_eq!(app.dialog(), Some(&Dialog::Friends));
    }

    #[test]
    fn collapsed_rooms_only_anchor_navigation_until_a_search_reveals_them() {
        let mut app = App::default();
        app.data.folders = vec![json!({"id": 1}), json!({"id": 2})];
        app.data.conversations = vec![
            json!({"id": 1, "folder":1}),
            json!({"id": 2, "folder":2, "username":"群一"}),
            json!({"id": 3, "folder":2, "username":"群二"}),
            json!({"id": 4, "folder":2, "username":"群三", "hidden":true}),
            json!({"id": 5}),
        ];
        let _ = app.update(Action::Sidebar(SidebarAction::ToggleFolder(2)));
        app.timeline.id = 1;
        assert_eq!(app.adjacent(false), Some(5));
        app.timeline.id = 2;
        assert_eq!(app.adjacent(true), Some(1));
        assert_eq!(app.adjacent(false), Some(5));
        app.sidebar.search.query = " 群 ".into();
        assert_eq!(app.adjacent(false), Some(3));
        app.timeline.id = 3;
        assert_eq!(app.adjacent(false), None);
        app.sidebar.search.query = "  ".into();
        assert_eq!(app.adjacent(true), Some(1));
        let _ = app.update(Action::Sidebar(SidebarAction::ToggleFolder(2)));
        assert_eq!(app.adjacent(true), Some(2));
        app.sidebar.collapsed.insert(0);
        app.timeline.id = 1;
        assert_eq!(app.adjacent(false), Some(2));
    }

    #[test]
    fn folder_counters_skip_hidden_and_muted_rooms_until_expiry() {
        let rooms = [
            json!({"unread":3}),
            json!({"unread":7,"hidden":true}),
            json!({"unread":2,"notification_level":2,"mute_until":50,"unread_mention":true}),
            json!({"unread":99,"notification_level":2}),
            json!({"unread":0,"marked_unread":true,"unread_mention":true}),
        ];
        let rows = rooms.iter().collect::<Vec<_>>();
        assert_eq!(folder_unread(&rows, 49), 3);
        assert_eq!(folder_unread(&rows, 50), 5);
        assert_eq!(unread_badges(&rooms[2]), (true, "2".into()));
        assert_eq!(unread_badges(&rooms[4]), (false, "•".into()));
    }

    #[test]
    fn collapse_preferences_are_isolated_by_server_and_account() {
        let file = folder_file("ws://local/ws", 7);
        assert_eq!(file, folder_file(" ws://local/ws ", 7));
        assert_ne!(file, folder_file("ws://local/ws", 8));
        assert_ne!(file, folder_file("ws://other/ws", 7));
        assert!(!file.contains('/'));
    }

    #[test]
    fn remarks_do_not_hide_the_original_nickname() {
        let mut app = App::default();
        app.data
            .conversations
            .push(json!({"id":7,"kind":"direct","user":2,
            "username":"alice","nickname":"小云","remark":"同事"}));
        for query in ["同事", "ALICE", "小云"] {
            app.sidebar.search.query = query.into();
            assert_eq!(app.adjacent(false), Some(7), "{query}");
        }
    }

    #[test]
    fn navigation_filters_by_the_complete_last_message_preview() {
        let mut app = App::default();
        app.data.conversations = vec![
            json!({"id":1,"last":{"text":"internal","attachment":{"filename":"报告.pdf"}}}),
            json!({"id":2,"last":{"content":"poll","text":format!("{}终稿", "字".repeat(60))}}),
        ];
        for (query, expected) in [
            ("[文件]", Some(1)),
            ("internal", None),
            ("终稿", Some(2)),
            ("[投票]", Some(2)),
        ] {
            app.sidebar.search.query = query.into();
            assert_eq!(app.adjacent(false), expected);
        }
        app.data.conversations[1]["last"]["deleted"] = true.into();
        assert_eq!(app.adjacent(false), None);
        app.sidebar.search.query = "已撤回".into();
        assert_eq!(app.adjacent(false), Some(2));
    }

    #[test]
    fn navigation_uses_folder_order_and_skips_filtered_or_hidden_chats() {
        let mut app = App::default();
        app.data.folders = vec![json!({"id": 2}), json!({"id": 1})];
        app.data.conversations = vec![
            json!({"id": 3, "nickname": "组一", "folder": 1}),
            json!({"id": 4, "nickname": "组二", "folder": 2}),
            json!({"id": 5, "nickname": "组内隐藏", "folder": 2, "hidden": true}),
            json!({"id": 6, "nickname": "其他", "folder": 2}),
            json!({"id": 7, "nickname": "组外"}),
        ];
        app.timeline.id = 4;
        assert_eq!(app.adjacent(true), None);
        assert_eq!(app.adjacent(false), Some(6));
        app.sidebar.search.query = "组".into();
        assert_eq!(app.adjacent(false), Some(3));
        app.timeline.id = 6;
        assert_eq!(app.adjacent(false), Some(3));
        assert_eq!(app.adjacent(true), Some(4));
        app.timeline.id = 7;
        assert_eq!(app.adjacent(true), Some(3));
        assert_eq!(app.adjacent(false), None);
    }
}
