use chat_ui_media::preferences::folder_file;
mod search;
use super::*;
use crate::view::*;
use iced::{
    Center, Fill, Padding, Rectangle, Vector,
    advanced::widget::{
        self, Id, Operation,
        operation::{Outcome, Scrollable},
    },
    widget::{
        button, column, container, mouse_area, opaque, row, scrollable, space, stack, svg, text,
        text_input,
    },
};
pub(crate) use search::{QuickAction, QuickSearch};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub enum SidebarMenu {
    #[default]
    Closed,
    Account,
    New,
    Room(i64, f32, RoomMenu),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RoomMenu {
    Quick,
    Notifications,
    Move,
}

fn muted(room: &Value, now: i64) -> bool {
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

fn status_icon(bytes: &'static [u8]) -> Ui<'static> {
    svg(svg::Handle::from_memory(bytes))
        .width(16)
        .height(16)
        .style(|theme, _| svg::Style {
            color: Some(secondary(theme)),
        })
        .into()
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

impl App {
    pub fn restore_folders(&mut self, user: i64) {
        self.collapsed_folders =
            preferences::load(&folder_file(&self.account.server, user)).unwrap_or_default();
    }

    pub(crate) fn drop_room(&mut self, target: Option<i64>, folder: i64) -> Task<Action> {
        let Some(id) = self.drag_room.take() else {
            return Task::none();
        };
        let source = find(&self.data.conversations, id);
        if source.is_null()
            || source["hidden"] == true
            || self.quick_scope.is_some()
            || !self.form.filter.trim().is_empty()
        {
            return Task::none();
        }
        if target == Some(id) {
            return self.open(id, None);
        }
        if self.connected
            && number(&source["folder"]) != folder
            && (folder == 0 || !find(&self.data.folders, folder).is_null())
        {
            self.call(
                "move_conversation_to_folder",
                json!({"conversation":id,"folder":folder}),
            );
        }
        Task::none()
    }

    pub fn toggle_folder(&mut self, folder: i64) {
        if !self.collapsed_folders.remove(&folder) {
            self.collapsed_folders.insert(folder);
        }
        if self.user > 0
            && preferences::save(
                &folder_file(&self.account.server, self.user),
                &self.collapsed_folders,
            )
            .is_err()
        {
            self.info = "无法保存会话分组的折叠状态".into();
        }
    }

    fn collapsed(&self, folder: &Value) -> bool {
        !self.data.folders.is_empty()
            && self.form.filter.trim().is_empty()
            && self.collapsed_folders.contains(&number(&folder["id"]))
    }

    pub fn mute_expiry(&self) -> Subscription<Action> {
        let timestamp = now();
        let next = self
            .data
            .conversations
            .iter()
            .filter(|room| room["notification_level"] == 2 && room["hidden"] != true)
            .map(|room| number(&room["mute_until"]))
            .filter(|&until| until > timestamp)
            .min();
        match next {
            None => Subscription::none(),
            Some(until) => Subscription::run_with(until, |&until| {
                iced::futures::stream::once(async move {
                    let wait = until.saturating_sub(now()).max(0) as u64;
                    tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
                    Action::Tick
                })
            }),
        }
    }

    pub fn sync_sidebar_menu(&mut self) {
        if let SidebarMenu::Room(id, _, _) = self.sidebar_menu {
            let room = find(&self.data.conversations, id);
            if !self.connected || room.is_null() || room["hidden"] == true {
                self.sidebar_menu = SidebarMenu::Closed;
            }
        }
    }

    pub fn mute_for(&mut self, id: i64, hours: u8) {
        let until = now() + i64::from(hours) * 3_600_000;
        self.call(
            "set_notification_level",
            json!({"conversation":id,"level":2,"until":until}),
        );
    }

    fn folders(&self, anchor: Option<i64>) -> impl Iterator<Item = (&Value, Vec<&Value>)> {
        let filter = chat_client::RoomFilter::new(&self.form.filter);
        let folders = &self.data.folders;
        let mut groups: HashMap<i64, Vec<&Value>> = HashMap::new();
        for chat in &self.data.conversations {
            let matches = filter.is_empty()
                || filter.matches(&[
                    name(chat),
                    string(&chat["username"]),
                    string(&chat["nickname"]),
                    &chat_client::conversation_preview(&chat["last"]),
                ]);
            if chat["id"].as_i64() != anchor && (chat["hidden"] == true || !matches) {
                continue;
            }
            let folder = if folders.is_empty() {
                0
            } else {
                number(&chat["folder"])
            };
            groups.entry(folder).or_default().push(chat);
        }
        folders
            .iter()
            .chain(std::iter::once(&Value::Null))
            .filter_map(move |group| {
                let rows = groups.remove(&number(&group["id"])).unwrap_or_default();
                (filter.is_empty() || !rows.is_empty()).then_some((group, rows))
            })
    }

    pub fn adjacent(&self, previous: bool) -> Option<i64> {
        let ids = self
            .folders(Some(self.timeline.id))
            .flat_map(|(folder, rows)| {
                let collapsed = self.collapsed(folder);
                rows.into_iter()
                    .filter(move |c| !collapsed || c["id"] == self.timeline.id)
            })
            .map(|c| number(&c["id"]));
        chat_client::adjacent_conversation(ids, self.timeline.id, previous)
    }

    fn room_menu(
        &self,
        id: i64,
        top: f32,
        section: RoomMenu,
    ) -> iced::widget::Column<'static, Action> {
        let room = find(&self.data.conversations, id);
        let switch = |panel| Action::Sidebar(SidebarMenu::Room(id, top, panel));
        let mut menu = column![heading(clipped_preview(name(room), 10))];
        if section != RoomMenu::Quick {
            menu = menu.push(link("返回", switch(RoomMenu::Quick)));
        }
        match section {
            RoomMenu::Quick => {
                for (title, action) in quick_actions(room, now()) {
                    menu = menu.push(link(title, action));
                }
                menu = menu.push(link("通知设置", switch(RoomMenu::Notifications)));
                if !self.data.folders.is_empty() {
                    menu = menu.push(link("移动到分组", switch(RoomMenu::Move)));
                }
                menu.push(rpc(
                    "隐藏会话",
                    "hide_conversation",
                    json!({"conversation":id}),
                ))
            }
            RoomMenu::Notifications => {
                let until = number(&room["mute_until"]);
                if muted(room, now()) && until > 0 {
                    menu = menu.push(hint(format!(
                        "免打扰至 {}",
                        date(&room["mute_until"], "%m-%d %H:%M")
                    )));
                }
                let level = |value| {
                    Action::Call(
                        "set_notification_level",
                        json!({"conversation":id,"level":value,"until":0}),
                    )
                };
                menu = menu.push(link("全部通知", level(0)));
                if room["kind"] == "group" {
                    menu = menu.push(link("仅提及", level(1)));
                }
                menu.push(link("免打扰 1 小时", Action::MuteFor(id, 1)))
                    .push(link("免打扰 8 小时", Action::MuteFor(id, 8)))
                    .push(link("永久免打扰", level(2)))
            }
            RoomMenu::Move => {
                for folder in self
                    .data
                    .folders
                    .iter()
                    .chain(std::iter::once(&Value::Null))
                {
                    let target = number(&folder["id"]);
                    if target != number(&room["folder"]) {
                        menu = menu.push(rpc(
                            clipped_preview(folder["name"].as_str().unwrap_or("移出分组"), 11),
                            "move_conversation_to_folder",
                            json!({"conversation":id,"folder":target}),
                        ));
                    }
                }
                menu
            }
        }
    }

    pub fn with_sidebar_menu<'a>(&'a self, content: Ui<'a>) -> Ui<'a> {
        let main = stack![content];
        let count = items(&self.data.requests["incoming"]).len();
        let menu = match self.sidebar_menu {
            SidebarMenu::Closed => return main.into(),
            SidebarMenu::Account => column![
                row![
                    self.avatar(&self.account.username, self.user, false),
                    column![
                        text(clip(&self.account.username, 13)).font(BOLD),
                        hint(if self.connected {
                            "在线"
                        } else {
                            "重连中"
                        })
                    ],
                ]
                .align_y(Center)
                .spacing(10),
                link("消息", Action::Show(Page::Chat)),
                link(
                    if count == 0 {
                        "联系人".into()
                    } else {
                        format!("联系人 · {count}")
                    },
                    Action::Show(Page::Contacts)
                ),
                link("收藏", Action::Show(Page::Bookmarks)),
                link("频道", Action::Show(Page::Channels)),
                link("搜索聊天记录", Action::Search(false)),
                rpc("全部已读", "mark_conversations_read", json!({})),
                link("设置", Action::Show(Page::Settings))
            ],
            SidebarMenu::New => column![
                link("添加好友", Action::Show(Page::Contacts)),
                link("创建或加入群聊", Action::Show(Page::NewGroup)),
                link("发现或创建频道", Action::Show(Page::Channels))
            ],
            SidebarMenu::Room(id, top, section) => self.room_menu(id, top, section),
        };
        let menu = menu.spacing(6);
        let (left, top, contents): (_, _, Ui<'_>) = match self.sidebar_menu {
            SidebarMenu::Room(_, top, _) => (
                f32::from(self.skin().metrics.sidebar.width) - 80.,
                top,
                container(scrollable(menu).height(iced::Length::Shrink))
                    .max_height(300)
                    .into(),
            ),
            SidebarMenu::New => (
                f32::from(self.skin().metrics.sidebar.width) - 236.,
                0.,
                menu.into(),
            ),
            _ => (12., 0., menu.into()),
        };
        let popup = container(contents)
            .padding(12)
            .width(224)
            .style(|t| container::Style {
                border: iced::border::rounded(skin(t).metrics.radius.medium)
                    .width(1)
                    .color(rgb(skin(t).colors.border)),
                ..container::background(surface(t))
            });
        let close = Action::Sidebar(SidebarMenu::Closed);
        let backdrop = mouse_area(iced::widget::Space::new().width(Fill).height(Fill))
            .on_press(close.clone())
            .on_right_press(close);
        main.push(backdrop)
            .push(
                container(opaque(popup))
                    .padding(Padding::ZERO.left(left).top(self.header_height() + top)),
            )
            .into()
    }

    pub fn header_height(&self) -> f32 {
        let bar = &self.skin().metrics.sidebar;
        f32::from(bar.header_height())
    }

    pub fn sidebar(&self) -> Ui<'_> {
        let bar = &self.skin().metrics.sidebar;
        let menu = Icon::Menu.button(
            "主菜单",
            Action::Sidebar(SidebarMenu::Account),
            &self.skin().metrics,
        );
        let metrics = &self.skin().metrics;
        let font = &metrics.font;
        let mode = self.mode();
        let line = (f32::from(font.meta) * 1.5).ceil();
        let padding = (f32::from(metrics.control.input) + 2. - line) / 2.;
        let search = input("搜索", &self.form.filter, Field::Filter)
            .id("quick-search")
            .font(appearance::text_font(font))
            .size(f32::from(font.meta))
            .line_height(text::LineHeight::Absolute(iced::Pixels(line)))
            .padding(Padding::from([padding, 12.]).left(34))
            .style(move |theme: &Theme, status| {
                use appearance::Preference::*;
                let mut style = input_style(theme, status);
                style.border.radius = match mode {
                    Xp | Platinum => 0,
                    Aqua => 11,
                    _ => metrics.radius.large,
                }
                .into();
                if matches!(status, text_input::Status::Active) {
                    style.border.color = match mode {
                        Xp => rgb(skin(theme).colors.input_border),
                        Platinum => iced::color!(0x555555),
                        Aqua => iced::color!(0xa6a6a6),
                        _ => rgb(skin(theme).colors.border),
                    };
                }
                style
            });
        let timestamp = now();
        let (chats, first) = if !self.form.filter.trim().is_empty() {
            self.quick_list(timestamp)
        } else if self.quick_scope.is_some() {
            (
                column![container(hint("输入关键词查找本会话中的消息")).padding(12)],
                None,
            )
        } else {
            let mut chats = column![];
            let mut empty = true;
            for (folder, rows) in self.folders(None) {
                if !self.data.folders.is_empty() {
                    let collapsed = self.collapsed(folder);
                    empty = false;
                    chats = chats.push(self.folder_header(
                        folder,
                        collapsed,
                        folder_unread(&rows, timestamp),
                    ));
                    if collapsed {
                        continue;
                    }
                }
                for c in rows {
                    empty = false;
                    chats = chats.push(self.conversation_row(c, timestamp));
                }
            }
            if empty {
                chats = chats.push(container(hint("暂时没有会话")).padding(12));
            }
            (chats, None)
        };
        let search = search.on_submit_maybe(first);
        let lens = status_icon(include_bytes!("../../../qt/resources/icons/search.svg"));
        let top = row![
            menu,
            stack![search, container(lens).center_x(30).center_y(Fill)],
            Icon::Add.button(
                "添加好友、群聊或频道",
                Action::Sidebar(SidebarMenu::New),
                &self.skin().metrics
            )
        ]
        .padding(margins(bar.header_margins))
        .spacing(f32::from(bar.header_spacing))
        .align_y(Center);
        let mut panel_content = column![self.header(top)];
        if let Some(scope) = self.quick_scope {
            let title = name(find(&self.data.conversations, scope));
            panel_content = panel_content.push(
                row![
                    hint(format!("在「{}」中搜索", clipped_preview(title, 10))),
                    space::horizontal(),
                    link("退出", Action::Quick(QuickAction::ClearScope))
                ]
                .align_y(Center)
                .padding([4, 10]),
            );
        }
        container(panel_content.push(scrollable(chats.width(Fill)).id("rooms").height(Fill)))
            .width(f32::from(bar.width))
            .height(Fill)
            .style(|theme| panel(rgb(skin(theme).colors.chat_sidebar), 0.))
            .into()
    }

    fn folder_header(&self, folder: &Value, collapsed: bool, unread: i64) -> Ui<'static> {
        let metrics = &self.skin().metrics.conversation;
        let icon = if collapsed {
            status_icon(include_bytes!(
                "../../../qt/resources/icons/chevron-right.svg"
            ))
        } else {
            status_icon(include_bytes!(
                "../../../qt/resources/icons/chevron-down.svg"
            ))
        };
        let mut header = row![
            icon,
            container(hint(clipped_preview(
                folder["name"].as_str().unwrap_or("未分组"),
                13
            )))
            .width(Fill)
            .clip(true)
        ]
        .align_y(Center)
        .spacing(6);
        if unread > 0 {
            header = header.push(self.unread_badge(
                chat_theme::conversation::unread_label(unread, false),
                false,
                false,
            ));
        }
        let target = number(&folder["id"]);
        let dragging = self.drag_room.is_some();
        let header = button(header)
            .width(Fill)
            .padding(
                Padding::from([7, metrics.right])
                    .left(f32::from(metrics.left + metrics.avatar / 2) - 8.),
            )
            .style(move |theme, status| button::Style {
                background: (status == button::Status::Hovered).then(|| {
                    if dragging {
                        active_bg(theme)
                    } else {
                        surface(theme)
                    }
                    .into()
                }),
                ..Default::default()
            })
            .on_press(Action::ToggleFolder(target));
        mouse_area(header)
            .on_release(Action::DropRoom {
                target: None,
                folder: target,
            })
            .into()
    }

    fn unread_badge(&self, label: String, active: bool, quiet: bool) -> Ui<'static> {
        let metrics = &self.skin().metrics.conversation;
        let font = &self.skin().metrics.font;
        let c = &self.skin().colors;
        let (background, foreground) = if active && self.mode() == appearance::Preference::Dark {
            (c.text, c.selected)
        } else if quiet {
            (c.text_secondary, c.on_accent)
        } else {
            (c.accent, c.on_accent)
        };
        let height = f32::from(metrics.unread_height);
        let single = label.chars().count() == 1;
        let badge = container(
            text(label)
                .size(f32::from(font.small))
                .font(appearance::semibold(font))
                .color(rgb(foreground)),
        );
        let badge = if single {
            badge.center(height)
        } else {
            badge.padding([0, metrics.unread_padding]).center_y(height)
        };
        badge
            .style(move |_| panel(rgb(background), height / 2.))
            .into()
    }

    pub fn room_avatar(&self, c: &Value, size: u16) -> Ui<'_> {
        let id = number(&c["id"]);
        if Access::of(c).channel() {
            self.initial_avatar(name(c), Some(id), size)
        } else {
            let group = c["kind"] == "group";
            self.avatar_sized(
                name(c),
                if group { id } else { number(&c["user"]) },
                group,
                size,
            )
        }
    }

    fn conversation_row(&self, c: &Value, timestamp: i64) -> Ui<'_> {
        let metrics = &self.skin().metrics.conversation;
        let id = number(&c["id"]);
        let last = &c["last"];
        let channel = Access::of(c).channel();
        let mut preview = if let Some(d) = self.drafts.get(&id).filter(|d| !d.text.is_empty()) {
            let draft = clipped_preview(&d.text, if channel { 4 } else { 10 });
            format!("[草稿] {}", draft.replace(['\n', '\r', '\t'], " "))
        } else {
            clipped_preview(
                &chat_client::conversation_preview(last),
                if channel { 9 } else { 14 },
            )
        };
        if channel {
            preview = format!("频道 #{id} · {preview}");
        }
        let font = &self.skin().metrics.font;
        let active = if self.form.filter.trim().is_empty() {
            self.timeline.id == id && self.page == Page::Chat
        } else {
            self.quick.highlights(id)
        };
        let quiet = muted(c, timestamp);
        let muted = |t: &Theme| text::Style {
            color: Some(rgb(skin(t).colors.text_muted)),
        };
        let mut line = row![
            container(
                text(clipped_preview(name(c), 9))
                    .size(f32::from(font.title))
                    .font(appearance::semibold(font))
                    .wrapping(text::Wrapping::None)
            )
            .width(Fill)
            .clip(true),
        ]
        .align_y(Center)
        .spacing(4);
        if c["pinned"] == true {
            line = line.push(status_icon(include_bytes!(
                "../../../qt/resources/icons/pin.svg"
            )));
        }
        if quiet {
            line = line.push(status_icon(include_bytes!(
                "../../../qt/resources/icons/bell-off.svg"
            )));
        }
        let time = chat_theme::conversation::timestamp(number(&last["timestamp"]));
        if !time.is_empty() {
            line = line.push(
                text(time)
                    .font(appearance::text_font(font))
                    .size(f32::from(font.small))
                    .style(muted),
            );
        }
        let preview = container(
            text(preview)
                .font(appearance::text_font(font))
                .size(f32::from(font.meta))
                .wrapping(text::Wrapping::None)
                .style(muted),
        )
        .width(Fill)
        .clip(true);
        let mut sub = row![preview]
            .spacing(8)
            .height(f32::from(metrics.unread_height))
            .align_y(Center);
        let (mention, label) = unread_badges(c);
        if !label.is_empty() {
            let mut badges = row![].spacing(f32::from(metrics.unread_gap));
            if mention {
                badges = badges.push(self.unread_badge("@".into(), active, quiet));
            }
            sub = sub.push(badges.push(self.unread_badge(label, active, quiet)));
        }
        let row = row![
            self.room_avatar(c, metrics.avatar),
            column![line, sub].spacing(4).width(Fill)
        ]
        .spacing(f32::from(metrics.text_left - metrics.left - metrics.avatar))
        .align_y(Center);
        let mut content = stack![
            container(row)
                .id(room_id(id))
                .center_y(f32::from(metrics.row_height))
        ];
        if c["kind"] == "direct" && self.data.presence.is_online(number(&c["user"])) {
            let dot = container(space::horizontal().width(12).height(12)).style(move |t| {
                let colors = &skin(t).colors;
                let background = if active {
                    colors.selected
                } else {
                    colors.chat_sidebar
                };
                container::background(rgb(colors.online))
                    .border(iced::border::rounded(6).width(2).color(rgb(background)))
            });
            let x = f32::from(metrics.avatar) - 10.;
            let y = x + (f32::from(metrics.row_height) - f32::from(metrics.avatar)) / 2.;
            content = content.push(iced::widget::pin(dot).x(x).y(y));
        }
        let padded = container(content)
            .padding(
                Padding::ZERO
                    .left(f32::from(metrics.left))
                    .right(f32::from(metrics.right)),
            )
            .width(Fill);
        let content: Ui<'_> = if self.data.folders.is_empty() || !self.form.filter.trim().is_empty()
        {
            padded.into()
        } else {
            mouse_area(padded)
                .on_press(Action::DragRoom(id))
                .on_release(Action::DropRoom {
                    target: Some(id),
                    folder: number(&c["folder"]),
                })
                .interaction(if self.drag_room.is_some() {
                    iced::mouse::Interaction::Grabbing
                } else {
                    iced::mouse::Interaction::Pointer
                })
                .into()
        };
        let entry = button(content)
            .padding(0)
            .width(Fill)
            .on_press(Action::Open(id, None))
            .style(move |theme: &Theme, status| button::Style {
                background: Some(
                    if active {
                        active_bg(theme)
                    } else if status == button::Status::Hovered {
                        rgb(skin(theme).colors.canvas_hover)
                    } else {
                        rgb(skin(theme).colors.chat_sidebar)
                    }
                    .into(),
                ),
                text_color: theme.palette().text,
                ..Default::default()
            });
        mouse_area(entry)
            .on_right_press(Action::RoomContext(id))
            .into()
    }
}

fn quick_actions(room: &Value, timestamp: i64) -> Vec<(&'static str, Action)> {
    let id = number(&room["id"]);
    let pin = room["pinned"] != true;
    let mark = room["marked_unread"] != true;
    let quiet = muted(room, timestamp);
    let mut actions = vec![
        (
            if pin { "置顶会话" } else { "取消置顶" },
            Action::Call(
                "set_conversation_pinned",
                json!({"conversation":id,"pinned":pin}),
            ),
        ),
        (
            if mark {
                "标记未读"
            } else {
                "清除未读标记"
            },
            Action::Call("set_unread_mark", json!({"conversation":id,"marked":mark})),
        ),
    ];
    if number(&room["unread"]) > 0 {
        actions.push((
            "标为已读",
            Action::Call("mark_conversations_read", json!({"conversation":id})),
        ));
    }
    actions.push((
        if quiet { "开启通知" } else { "免打扰" },
        Action::Call(
            "set_notification_level",
            json!({"conversation":id,"level":if quiet {0} else {2},"until":0}),
        ),
    ));
    actions
}

fn clipped_preview(text: &str, full_width_chars: usize) -> String {
    let limit = full_width_chars * 2;
    let mut width = 0;
    let mut before_ellipsis = 0;
    for (offset, grapheme) in text.grapheme_indices(true) {
        width += grapheme.width();
        if width > limit {
            return format!("{}…", &text[..before_ellipsis]);
        }
        if width < limit {
            before_ellipsis = offset + grapheme.len();
        }
    }
    text.to_owned()
}

fn room_id(id: i64) -> Id {
    format!("room-{id}").into()
}

struct LocateRoom {
    target: Id,
    viewport: Rectangle,
    bounds: Option<Rectangle>,
    context: Option<i64>,
}

pub fn reveal(id: i64) -> Task<Action> {
    locate(room_id(id), None)
}

pub fn context_menu(id: i64) -> Task<Action> {
    locate(room_id(id), Some(id))
}

fn locate(target: Id, context: Option<i64>) -> Task<Action> {
    widget::operate(LocateRoom {
        target,
        viewport: Rectangle::default(),
        bounds: None,
        context,
    })
}

impl Operation<Action> for LocateRoom {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Action>)) {
        visit(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        offset: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new("rooms")) {
            self.viewport = bounds + offset;
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.target) {
            self.bounds = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<Action> {
        let Some(bounds) = self.bounds else {
            return Outcome::None;
        };
        let top = bounds.y - self.viewport.y;
        if let Some(id) = self.context {
            let y = top.clamp(0., (self.viewport.height - 332.).max(0.));
            return Outcome::Some(Action::Sidebar(SidebarMenu::Room(id, y, RoomMenu::Quick)));
        }
        let delta = top.min(0.) + (top + bounds.height - self.viewport.height).max(0.);
        if delta == 0. {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(widget::operation::scrollable::scroll_by(
            Id::new("rooms"),
            operation::AbsoluteOffset { x: 0., y: delta },
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_drag_does_not_open_the_room_on_release() {
        let mut app = App::default();
        app.data.folders = vec![json!({"id":1})];
        app.data.conversations = vec![json!({"id":2,"kind":"group"})];
        let release = Action::DropRoom {
            target: Some(2),
            folder: 0,
        };
        let _ = app.update(Action::DragRoom(2));
        let _ = app.update(Action::Focus(false));
        let _ = app.update(release.clone());
        assert_eq!(app.timeline.id, 0);
        let _ = app.update(Action::DragRoom(2));
        let _ = app.update(Action::Escape);
        let _ = app.update(release.clone());
        assert_eq!(app.timeline.id, 0);
        let _ = app.update(Action::DragRoom(2));
        let _ = app.update(release);
        assert_eq!(app.timeline.id, 2);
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
        let _ = app.update(Action::ToggleFolder(2));
        app.timeline.id = 1;
        assert_eq!(app.adjacent(false), Some(5));
        app.timeline.id = 2;
        assert_eq!(app.adjacent(true), Some(1));
        assert_eq!(app.adjacent(false), Some(5));
        app.form.filter = " 群 ".into();
        assert_eq!(app.adjacent(false), Some(3));
        app.timeline.id = 3;
        assert_eq!(app.adjacent(false), None);
        app.form.filter = "  ".into();
        assert_eq!(app.adjacent(true), Some(1));
        let _ = app.update(Action::ToggleFolder(2));
        assert_eq!(app.adjacent(true), Some(2));
        let _ = app.update(Action::ToggleFolder(0));
        assert_eq!(app.adjacent(false), None);
        app.data.folders.clear();
        assert_eq!(app.adjacent(false), Some(5));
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
    fn context_menu_targets_the_clicked_room_and_closes_when_it_disappears() {
        let mut app = App {
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 12;
        app.data.conversations = vec![
            json!({"id":12}),
            json!({"id":99,"pinned":true,"marked_unread":true,"unread":4,
                "notification_level":2,"mute_until":15}),
        ];
        let _ = app.update(Action::Sidebar(SidebarMenu::Room(99, 80., RoomMenu::Quick)));
        assert_eq!(app.timeline.id, 12);
        let room = &app.data.conversations[1];
        let actions = quick_actions(room, 14);
        for (_, action) in &actions {
            let Action::Call(_, params) = action else {
                panic!("不是会话操作")
            };
            assert_eq!(params["conversation"], 99);
        }
        assert!(
            matches!(&actions[0].1, Action::Call("set_conversation_pinned", p) if p["pinned"] == false)
        );
        assert!(
            matches!(&actions[1].1, Action::Call("set_unread_mark", p) if p["marked"] == false)
        );
        assert!(matches!(
            &actions[2].1,
            Action::Call("mark_conversations_read", _)
        ));
        assert!(
            matches!(&actions[3].1, Action::Call("set_notification_level", p) if p["level"] == 0)
        );
        assert!(
            matches!(&quick_actions(room, 15)[3].1, Action::Call("set_notification_level", p) if p["level"] == 2)
        );
        app.data.conversations.pop();
        app.sync_sidebar_menu();
        assert_eq!(app.sidebar_menu, SidebarMenu::Closed);
        assert_eq!(app.timeline.id, 12);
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
    fn previews_fit_narrow_labels_and_keep_whole_graphemes() {
        for text in [
            "[文件] Report.pdf",
            "[投票] Standup 时间",
            "一二三四五六七八九十一二三四",
        ] {
            assert_eq!(clipped_preview(text, 14), text);
        }
        assert_eq!(clipped_preview("A👩‍💻中文", 2), "A👩‍💻…");
        assert_eq!(clipped_preview("ab👩‍💻c", 2), "ab…");
    }

    #[test]
    fn remarks_do_not_hide_the_original_nickname() {
        let mut app = App::default();
        app.data
            .conversations
            .push(json!({"id":7,"kind":"direct","user":2,
            "username":"alice","nickname":"小云","remark":"同事"}));
        for query in ["同事", "ALICE", "小云"] {
            app.form.filter = query.into();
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
            app.form.filter = query.into();
            assert_eq!(app.adjacent(false), expected);
        }
        app.data.conversations[1]["last"]["deleted"] = true.into();
        assert_eq!(app.adjacent(false), None);
        app.form.filter = "已撤回".into();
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
        app.form.filter = "组".into();
        assert_eq!(app.adjacent(false), Some(3));
        app.timeline.id = 6;
        assert_eq!(app.adjacent(false), Some(3));
        assert_eq!(app.adjacent(true), Some(4));
        app.timeline.id = 7;
        assert_eq!(app.adjacent(true), Some(3));
        assert_eq!(app.adjacent(false), None);
    }
}
