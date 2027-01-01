//! 会话列表。
use super::*;
use crate::kit::{Face, Kit, Press, Status, presence_dot};
use iced::Color;
use iced::widget::column;
use std::cell::RefCell;

const FOLDER_HEIGHT: f32 = 42.;
const CHEVRON: u16 = 16;

const TIME_WIDTH_LIMIT: usize = 256;
type TimeKey = (String, iced::Font, u8);
thread_local! {
    static TIME_WIDTHS: RefCell<HashMap<TimeKey, f32>> = RefCell::default();
}

/// 跨天后标签会改变，按实际显示的时间和字体复用宽度。
fn time_label(kit: Kit, millis: i64) -> Option<(String, f32)> {
    let label = chat_theme::conversation::timestamp(millis);
    if label.is_empty() {
        return None;
    }
    let font = kit.regular_font();
    let key = (label, font, kit.metrics().font.small);
    let width = TIME_WIDTHS.with_borrow_mut(|widths| {
        if let Some(&width) = widths.get(&key) {
            return width;
        }
        let width = kit.width(&key.0, Size::Small, font).ceil();
        if widths.len() >= TIME_WIDTH_LIMIT {
            widths.clear();
        }
        widths.insert(key.clone(), width);
        width
    });
    Some((key.0, width))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Folder(i64),
    Room(i64),
}

impl Row {
    pub(super) fn id(self) -> String {
        match self {
            Self::Folder(id) => format!("folder-{id}"),
            Self::Room(id) => format!("room-{id}"),
        }
    }
}

impl App {
    pub fn restore_folders(&mut self, user: i64) {
        self.sidebar.collapsed =
            preferences::load(&folder_file(&self.account.server, user)).unwrap_or_default();
    }

    pub(super) fn drop_room(&mut self, folder: i64) {
        let Some(id) = self.sidebar.drag.take() else {
            return;
        };
        let room = find(&self.data.conversations, id);
        if self.connected
            && self.listed(id)
            && number(&room["folder"]) != folder
            && (folder == 0 || !find(&self.data.folders, folder).is_null())
        {
            self.call(
                "move_conversation_to_folder",
                json!({"conversation":id,"folder":folder}),
            );
        }
    }

    pub(super) fn listed(&self, id: i64) -> bool {
        let room = find(&self.data.conversations, id);
        !room.is_null() && room["hidden"] != true
    }

    pub(super) fn toggle_folder(&mut self, folder: i64) {
        let collapsed = &mut self.sidebar.collapsed;
        if !collapsed.remove(&folder) {
            collapsed.insert(folder);
        }
        if self.user > 0
            && preferences::save(
                &folder_file(&self.account.server, self.user),
                &self.sidebar.collapsed,
            )
            .is_err()
        {
            self.fail("无法保存会话分组的折叠状态");
        }
    }

    fn collapsed(&self, folder: &Value) -> bool {
        !folder.is_null()
            && self.sidebar.search.query.trim().is_empty()
            && self.sidebar.collapsed.contains(&number(&folder["id"]))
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

    /// 按分组顺序排列的会话，未分组的在最后。`anchor` 即使不显示也保留。
    fn folders(&self, anchor: Option<i64>) -> impl Iterator<Item = (&Value, Vec<&Value>)> {
        let filter = chat_client::RoomFilter::new(&self.sidebar.search.query);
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

    fn list_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (folder, rooms) in self.folders(None) {
            if !folder.is_null() {
                rows.push(Row::Folder(number(&folder["id"])));
            }
            if !self.collapsed(folder) {
                rows.extend(rooms.iter().map(|room| Row::Room(number(&room["id"]))));
            }
        }
        rows
    }

    fn current_row(&self) -> Row {
        self.sidebar.current.unwrap_or(Row::Room(self.timeline.id))
    }

    pub(super) fn list_focused(&mut self, focused: bool) {
        if !focused {
            if std::mem::take(&mut self.sidebar.outlined) {
                self.sidebar.current = None;
            }
        } else if !self.sidebar.search.active() {
            let rows = self.list_rows();
            if !rows.contains(&self.current_row()) {
                self.sidebar.current = rows.first().copied();
                self.sidebar.outlined = true;
            }
        }
    }

    pub(super) fn step_room(&mut self, step: Step) -> Task<Action> {
        let rows = self.list_rows();
        let current = self.current_row();
        let from = rows.iter().position(|row| *row == current);
        let page = self.page_rows(self.skin().metrics.conversation.row_height.into());
        let Some(next) = stepped(from, rows.len(), step, page) else {
            return Task::none();
        };
        self.sidebar.current = Some(rows[next]);
        self.sidebar.outlined = false;
        reveal::scroll_to(ROOMS, rows[next].id())
    }

    pub(super) fn activate_current(&mut self) -> Task<Action> {
        if self.sidebar.search.active() {
            return match self.sidebar.search.current {
                Some(target) => self.choose_result(target),
                None => Task::none(),
            };
        }
        match self.current_row() {
            Row::Room(id) if id > 0 => self.open(id, None),
            _ => Task::none(),
        }
    }

    pub(super) fn open_from_avatar(&mut self, id: i64) -> Task<Action> {
        let room = find(&self.data.conversations, id);
        if room["kind"] == "direct" {
            let user = number(&room["user"]);
            return self.update(Action::Show(Dialog::User(user)));
        }
        let open = self.open(id, None);
        open.chain(self.update(Action::Show(Dialog::Room(id))))
    }

    pub(super) fn room_list(&self) -> Ui<'_> {
        let kit = self.kit();
        let timestamp = now();
        let mut list = column![];
        let mut empty = true;
        for (folder, rooms) in self.folders(None) {
            if !folder.is_null() {
                empty = false;
                list = list.push(self.folder_header(folder, folder_unread(&rooms, timestamp)));
                if self.collapsed(folder) {
                    continue;
                }
            } else if !self.data.folders.is_empty() && !rooms.is_empty() {
                let gap = f32::from(kit.metrics().conversation.section_gap);
                list = list.push(
                    container(kit.divider())
                        .height(gap)
                        .padding(Padding::ZERO.top((gap / 2.).floor())),
                );
            }
            for room in rooms {
                empty = false;
                list = list.push(self.room_row(room, timestamp));
            }
        }
        let content: Ui<'_> = if empty {
            self.no_rooms()
        } else {
            kit.scroll(list.width(Fill)).id(ROOMS).height(Fill).into()
        };
        let area = press(content)
            .width(Fill)
            .height(Fill)
            .skip_focus()
            .on_context(|spot| Action::Sidebar(SidebarAction::Menu(Subject::List, spot)));
        self.list_area(area)
    }

    fn no_rooms(&self) -> Ui<'_> {
        let kit = self.kit();
        if !self.data.permissions_synced && self.data.conversations.is_empty() {
            return search::centered(kit.loading("正在加载…"));
        }
        let button = |label, dialog| {
            kit.button(label, Look::Footer)
                .on_press_maybe(self.connected.then_some(Action::Show(dialog)))
                .into()
        };
        kit.empty_state(
            Some(icon!("chat")),
            "暂无会话",
            "",
            vec![
                button("添加好友", Dialog::AddFriend),
                button("创建群聊", Dialog::CreateGroup),
            ],
        )
    }

    /// 会话和申请共用的整行布局：头像在左，文字从固定位置开始。
    pub(super) fn room_list_row<'a>(
        &self,
        avatar: impl Into<Ui<'a>>,
        labels: impl Into<Ui<'a>>,
    ) -> Press<'a> {
        let sizes = &self.skin().metrics.conversation;
        let content = row![
            container(avatar.into()).center_y(Fill),
            space::horizontal().width(f32::from(sizes.text_left - sizes.left - sizes.avatar)),
            labels.into()
        ];
        press(content)
            .width(Fill)
            .height(f32::from(sizes.row_height))
            .padding(
                Padding::ZERO
                    .left(f32::from(sizes.left))
                    .right(f32::from(sizes.right)),
            )
    }

    pub(super) fn row_text_width(&self) -> f32 {
        let metrics = &self.skin().metrics;
        let sizes = &metrics.conversation;
        f32::from(metrics.sidebar.width - sizes.text_left - sizes.right)
    }

    fn folder_header(&self, folder: &Value, unread: i64) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().conversation;
        let id = number(&folder["id"]);
        let chevron = if self.collapsed(folder) {
            icon!("chevron-right")
        } else {
            icon!("chevron-down")
        };
        let left = f32::from(sizes.left) + f32::from(sizes.avatar - CHEVRON) / 2.;
        let mut room = f32::from(kit.metrics().sidebar.width) - left - f32::from(CHEVRON) - 6. - 8.;
        let badge = (unread > 0).then(|| {
            let label = chat_theme::conversation::unread_label(unread, false);
            self.unread_badge(label, false, false)
        });
        if let Some((_, width)) = &badge {
            room -= width + f32::from(sizes.right);
        }
        let label = kit.elide(
            string(&folder["name"]),
            Size::Body,
            kit.regular_font(),
            room,
        );
        let content = row![
            kit.glyph(chevron, CHEVRON, rgb(c.text_secondary)),
            space::horizontal().width(6),
            kit.secondary(label, Size::Body),
            space::horizontal()
        ]
        .push(badge.map(|(badge, _)| badge))
        .align_y(Center);
        press(container(content).center_y(Fill))
            .id(Row::Folder(id).id())
            .width(Fill)
            .height(FOLDER_HEIGHT)
            .padding(Padding::ZERO.left(left).right(f32::from(sizes.right)))
            .skip_focus()
            .on_press(Action::Sidebar(SidebarAction::ToggleFolder(id)))
            .on_drop(self.drop_action(id))
            .on_context(move |spot| Action::Sidebar(SidebarAction::Menu(Subject::Folder(id), spot)))
            .paint(move |status, _| Face {
                background: matches!(status, Status::Hovered | Status::Pressed)
                    .then(|| rgb(c.surface).into()),
                ..Face::default()
            })
            .into()
    }

    fn drop_action(&self, folder: i64) -> Option<Action> {
        self.sidebar
            .drag
            .map(|_| Action::Sidebar(SidebarAction::Drop(folder)))
    }

    /// 未读标记和它的宽度。
    fn unread_badge(&self, label: String, active: bool, quiet: bool) -> (Ui<'static>, f32) {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().conversation;
        let dark = self.mode() == appearance::Preference::Dark;
        let (fill, ink) = match (active, quiet) {
            (true, _) if dark => (c.text, c.selected),
            (true, true) => (c.text_secondary, c.on_accent),
            (false, true) => (c.border_strong, c.on_accent),
            (_, false) => (c.accent, c.on_accent),
        };
        let height = f32::from(sizes.unread_height);
        let font = kit.semibold_font();
        let width = (kit.width(&label, Size::Small, font).ceil()
            + 2. * f32::from(sizes.unread_padding))
        .max(height);
        let badge = container(kit.semibold(label, Size::Small).color(rgb(ink)))
            .center_x(width)
            .center_y(height)
            .style(move |_| container::background(rgb(fill)).border(border::rounded(height / 2.)));
        (badge.into(), width)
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

    fn row_avatar(&self, room: &Value) -> Ui<'_> {
        use chat_client::media::Avatar;
        const LETTER: f32 = 17.;
        let id = number(&room["id"]);
        let direct = room["kind"] == "direct";
        let picture = if direct {
            Some(Avatar::User(number(&room["user"])))
        } else {
            (room["kind"] == "group").then_some(Avatar::Group(id))
        };
        let size = self.skin().metrics.conversation.avatar;
        let key = (!direct).then_some(id);
        let picture = self.portrait(name(room), picture, key, size, Some(LETTER));
        let side = f32::from(size);
        let mut avatar = stack![picture].width(side).height(side);
        if direct && self.data.presence.is_online(number(&room["user"])) {
            let dot = presence_dot(rgb(self.skin().colors.online), 12.);
            avatar = avatar.push(iced::widget::pin(dot).x(side - 10.).y(side - 10.));
        }
        press(avatar)
            .skip_focus()
            .on_press(Action::Sidebar(SidebarAction::Avatar(id)))
            .on_drag_maybe(self.drag_action(id))
            .on_drop(self.drop_action(number(&room["folder"])))
            .paint(|_, _| Face::default())
            .into()
    }

    fn drag_action(&self, room: i64) -> Option<Action> {
        (!self.data.folders.is_empty()).then_some(Action::Sidebar(SidebarAction::Drag(room)))
    }

    fn room_row(&self, room: &Value, timestamp: i64) -> Ui<'_> {
        let kit = self.kit();
        let c = kit.colors();
        let sizes = &kit.metrics().conversation;
        let id = number(&room["id"]);
        let row = Row::Room(id);
        let current = self.current_row() == row;
        let selected = current && !self.sidebar.outlined;
        let outlined = current && self.sidebar.outlined;
        let quiet = muted(room, timestamp);

        let mut title_width = self.row_text_width();
        let mut marks = iced::widget::row![];
        for (shown, icon) in [
            (room["pinned"] == true, icon!("pin")),
            (quiet, icon!("bell-off")),
        ] {
            if shown {
                let side = sizes.status_icon;
                title_width -= f32::from(side) + 3.;
                marks = marks.push(
                    container(kit.glyph(icon, side, rgb(c.text_secondary)))
                        .center_y(kit.line(Size::Title))
                        .padding(Padding::ZERO.left(3)),
                );
            }
        }
        if let Some((time, width)) = time_label(kit, number(&room["last"]["timestamp"])) {
            title_width -= width + 8.;
            marks = marks.push(
                container(kit.muted(time, Size::Small)).padding(Padding::ZERO.left(8).top(1)),
            );
        }
        let font = kit.semibold_font();
        let title = kit.elide(name(room), Size::Title, font, title_width.max(0.));
        let top = iced::widget::row![
            kit.semibold(title, Size::Title)
                .color(rgb(c.text))
                .wrapping(iced::widget::text::Wrapping::None)
                .width(Fill),
            marks
        ];

        let mut preview_width = self.row_text_width();
        let mut badges = iced::widget::row![].spacing(f32::from(sizes.unread_gap));
        let (mention, count) = unread_badges(room);
        if !count.is_empty() {
            preview_width -= 8.;
        }
        let labels = mention.then(|| "@".to_owned()).into_iter();
        for (index, label) in labels
            .chain((!count.is_empty()).then_some(count))
            .enumerate()
        {
            let (badge, width) = self.unread_badge(label, selected, quiet);
            preview_width -= width
                + if index > 0 {
                    f32::from(sizes.unread_gap)
                } else {
                    0.
                };
            badges = badges.push(badge);
        }
        let preview = chat_client::conversation_preview(&room["last"]);
        let preview = kit.elide(
            &preview,
            Size::Meta,
            kit.regular_font(),
            preview_width.max(0.),
        );
        let bottom = iced::widget::row![
            kit.muted(preview, Size::Meta)
                .wrapping(iced::widget::text::Wrapping::None)
                .width(Fill),
            container(badges).padding(Padding::ZERO.top(1))
        ];
        let labels = column![
            space::vertical().height(f32::from(sizes.name_top - 1)),
            container(top).height(f32::from(sizes.preview_top - sizes.name_top)),
            bottom
        ];
        self.room_list_row(self.row_avatar(room), labels)
            .id(row.id())
            .skip_focus()
            .on_press(Action::Open(id, None))
            .on_drag_maybe(self.drag_action(id))
            .on_drop(self.drop_action(number(&room["folder"])))
            .on_context(move |spot| Action::Sidebar(SidebarAction::Menu(Subject::Room(id), spot)))
            .paint(move |status, _| {
                let fill = rgb(if selected || status == Status::Pressed {
                    c.selected
                } else if status == Status::Hovered {
                    c.surface
                } else {
                    c.chat_sidebar
                });
                Face {
                    background: Some(fill.into()),
                    text: Some(fill),
                    border: if outlined {
                        border::width(1).color(rgb(c.focus))
                    } else {
                        border::color(Color::TRANSPARENT)
                    },
                    ..Face::default()
                }
            })
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chat_theme::Preference;

    #[test]
    fn time_widths_follow_the_displayed_label_and_font() {
        let mut kit = App::default().kit();
        let instant = 946_728_000_000;
        TIME_WIDTHS.with_borrow_mut(HashMap::clear);
        assert_eq!(time_label(kit, 0), None);
        for theme in [Preference::Light, Preference::Xp, Preference::Aqua] {
            kit.skin = theme.theme(false);
            let (label, width) = time_label(kit, instant).unwrap();
            assert_eq!(
                width,
                kit.width(&label, Size::Small, kit.regular_font()).ceil()
            );
            let count = TIME_WIDTHS.with_borrow(HashMap::len);
            assert_eq!(time_label(kit, instant + 1), Some((label, width)));
            assert_eq!(TIME_WIDTHS.with_borrow(HashMap::len), count);
        }
        for day in 1..=TIME_WIDTH_LIMIT {
            let _ = time_label(kit, instant + day as i64 * 172_800_000);
        }
        assert!(TIME_WIDTHS.with_borrow(HashMap::len) <= TIME_WIDTH_LIMIT);
    }
}
