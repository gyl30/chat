use super::*;
use iced::widget::{column, mouse_area, opaque, stack};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    #[default]
    Closed,
    Compose,
    Emoji(emoji::Tab),
    Message,
    Readers,
    Excerpt,
    Reactions,
    Edit,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bookmark {
    #[default]
    Unavailable,
    Loading,
    Known(bool),
}

impl Menu {
    pub(crate) fn dismiss_on(&mut self, action: &Action) {
        // 切换窗口不是放弃编辑，未保存的修改须保留。
        if *self == Self::Edit && matches!(action, Action::Focus(false)) {
            return;
        }
        if matches!(
            action,
            Action::Search(_)
                | Action::ToggleSelection(_)
                | Action::Show(_)
                | Action::StartCapture
                | Action::Media(media::MediaAction::Record)
                | Action::Files(
                    files::FileAction::Pick
                        | files::FileAction::Paste(_)
                        | files::FileAction::Download(_, _)
                        | files::FileAction::Drop(_)
                )
                | Action::Format
                | Action::MentionAll
                | Action::Edit(_)
                | Action::Send
                | Action::Reply(_)
                | Action::Copy(_)
                | Action::Call(_, _)
                | Action::Unpin { .. }
                | Action::Confirm(_, _, _)
                | Action::Focus(false)
        ) {
            *self = Self::Closed;
        }
    }
}

impl Timeline {
    pub(crate) fn select_message(&mut self, mid: i64, context: bool) {
        if !self.selection.is_empty() {
            return;
        }
        let message = find(&self.messages, mid);
        if message.is_null() || message["deleted"] == true {
            return;
        }
        self.menu = if context { Menu::Message } else { Menu::Closed };
        self.selected = if !context && self.selected == mid {
            0
        } else {
            mid
        };
        self.edit = EditDraft::default();
    }
}

impl App {
    pub(crate) fn toggle_menu(&mut self, menu: Menu) -> Task<Action> {
        if !self.in_chat()
            || (matches!(
                menu,
                Menu::Message | Menu::Readers | Menu::Reactions | Menu::Edit | Menu::Excerpt
            ) && self.timeline.selected == 0)
            || (menu == Menu::Readers
                && !self.can_show_readers(find(&self.timeline.messages, self.timeline.selected)))
        {
            return Task::none();
        }
        self.timeline.menu = if menu == self.timeline.menu {
            Menu::Closed
        } else {
            menu
        };
        if self.timeline.menu == Menu::Message {
            self.query_bookmark();
        }
        if self.timeline.menu == Menu::Excerpt {
            let m = find(&self.timeline.messages, self.timeline.selected);
            let text = chat_ui_media::rich_text::RichText::parse(
                string(&m["text"]),
                m["markdown"] == true,
            )
            .text();
            self.timeline.excerpt = iced::widget::text_editor::Content::with_text(&text);
            return operation::focus("excerpt");
        }
        if self.timeline.menu == Menu::Edit {
            let message = find(&self.timeline.messages, self.timeline.selected);
            self.timeline.edit = EditDraft::new(message);
            operation::focus("edit-message")
        } else {
            Task::none()
        }
    }

    pub(crate) fn query_bookmark(&mut self) {
        let mid = self.timeline.selected;
        self.timeline.bookmark = if self.connected
            && self.submit(Command::Call(
                "get_message_bookmark",
                json!({"message":mid}),
            )) {
            self.pending_bookmark_queries += 1;
            Bookmark::Loading
        } else {
            Bookmark::Unavailable
        };
    }

    pub(crate) fn finish_bookmark_query(&mut self, message: i64, saved: Option<bool>) {
        // 同一连接串行处理请求。菜单重开或其他设备修改收藏后，只启用最近一次查询的操作。
        self.pending_bookmark_queries = self.pending_bookmark_queries.saturating_sub(1);
        if self.pending_bookmark_queries == 0
            && self.timeline.menu == Menu::Message
            && (message == 0 || message == self.timeline.selected)
        {
            self.timeline.bookmark = saved.map_or(Bookmark::Unavailable, Bookmark::Known);
        }
    }

    fn can_show_readers(&self, message: &Value) -> bool {
        self.access(self.timeline.id) == Access::Group
            && self.data.members_room == self.timeline.id
            && !self.data.members.is_empty()
            && message["from"] == self.user
            && message["deleted"] != true
    }

    pub(crate) fn sync_message_menu(&mut self) {
        let mid = self.timeline.selected;
        if mid == 0 {
            return;
        }
        let message = find(&self.timeline.messages, mid);
        if message.is_null() || message["deleted"] == true {
            self.timeline.selected = 0;
            self.timeline.menu = Menu::Closed;
            self.timeline.edit = EditDraft::default();
        } else if self.timeline.menu == Menu::Readers && !self.can_show_readers(message) {
            self.timeline.menu = Menu::Closed;
        }
    }

    fn read_members(&self) -> Ui<'_> {
        let mid = self.timeline.selected;
        let mut members = column![].spacing(8);
        let mut count = 0;
        for member in &self.data.members {
            let id = number(&member["id"]);
            if self.timeline.receipts.member_read(id, mid) {
                members = members.push(
                    row![
                        self.avatar(name(member), id, false),
                        text(name(member)),
                        space::horizontal(),
                        hint("已读")
                    ]
                    .align_y(Center)
                    .spacing(10),
                );
                count += 1;
            }
        }
        if count == 0 {
            members = members.push(hint("暂无已读成员"));
        }
        column![
            row![
                heading(format!("已读成员 · {count}")),
                space::horizontal(),
                link("关闭", Action::Menu(Menu::Closed))
            ]
            .align_y(Center),
            scrollable(members).height(240)
        ]
        .width(340)
        .spacing(12)
        .into()
    }

    pub(super) fn actions(&self, m: &Value, access: Access) -> Ui<'_> {
        let mid = self.timeline.selected;
        let mut bar = row![].spacing(6).align_y(Center);
        if self.timeline.menu == Menu::Edit {
            bar = bar.push(self.timeline.edit.controls(mid));
        } else {
            bar = bar.push(link("复制", Action::Copy(string(&m["text"]).into())));
            if access.writable() {
                bar = bar.push(link("回复", Action::Reply(mid)));
            }
            if m["content"] == "message" {
                bar = bar.push(link("转发", Action::Show(Dialog::Forward(vec![mid]))));
            }
            if access.writable() {
                bar = bar.push(link("回应", Action::Menu(Menu::Reactions)));
            }
            bar = bar
                .push(link("更多", Action::Menu(Menu::Message)))
                .push(space::horizontal())
                .push(link("关闭", Action::Select(mid)));
        }
        container(bar)
            .padding(8)
            .style(|theme| panel(surface(theme), 12.))
            .into()
    }

    pub(super) fn with_menu<'a>(
        &'a self,
        body: Ui<'a>,
        selected: &Value,
        access: Access,
    ) -> Ui<'a> {
        // 菜单开合时保留消息列表的滚动位置。
        let base = stack![body].width(Fill).height(Fill);
        let valid = !selected.is_null() && selected["deleted"] != true;
        let popup: Ui<'_> = match self.timeline.menu {
            Menu::Emoji(tab) if access.writable() => self.emoji_picker(tab),
            Menu::Compose if access.writable() => self.compose_menu(access),
            Menu::Excerpt if valid => self.excerpt_menu(),
            Menu::Message if valid => self.message_menu(selected, access),
            Menu::Readers if self.can_show_readers(selected) => self.read_members(),
            Menu::Reactions if valid && access.writable() => self.reactions_menu(),
            _ => return base.into(),
        };
        let dismiss = Action::Menu(Menu::Closed);
        let backdrop = mouse_area(iced::widget::Space::new().width(Fill).height(Fill))
            .on_press(dismiss.clone())
            .on_right_press(dismiss);
        let picker = matches!(self.timeline.menu, Menu::Emoji(_));
        let popup = container(popup)
            .padding(if picker {
                margins(self.skin().metrics.emoji.margins)
            } else {
                iced::Padding::new(10.)
            })
            .style(|theme| container::Style {
                border: iced::border::rounded(12)
                    .width(1)
                    .color(theme.extended_palette().background.strong.color),
                shadow: iced::Shadow {
                    color: iced::Color::BLACK.scale_alpha(0.12),
                    offset: iced::Vector::new(0., 3.),
                    blur_radius: 12.,
                },
                ..panel(surface(theme), 12.)
            });
        let mut overlay = container(opaque(popup)).align_bottom(Fill);
        if picker {
            let compose = &self.skin().metrics.compose;
            overlay = overlay
                .align_right(Fill)
                .padding(iced::Padding::ZERO.right(f32::from(
                    compose.button_width + compose.input_spacing + compose.rows_margins[2],
                )));
        }
        base.push(backdrop).push(overlay).into()
    }

    fn excerpt_menu(&self) -> Ui<'_> {
        let content = &self.timeline.excerpt;
        let copy = if let Some(value) = content.selection().filter(|s| !s.is_empty()) {
            link("复制选中内容", Action::Copy(value))
        } else {
            link("复制全部", Action::Copy(content.text()))
        };
        column![
            hint("拖动鼠标选择需要复制的文字"),
            iced::widget::text_editor(content)
                .id("excerpt")
                .height(180)
                .on_action(Action::Excerpt),
            row![copy, link("关闭", Action::Menu(Menu::Closed))].spacing(8)
        ]
        .spacing(6)
        .into()
    }

    fn compose_menu(&self, access: Access) -> Ui<'_> {
        let draft = self.drafts.get(&self.timeline.id);
        let markdown = draft.is_some_and(|d| d.markdown);
        let mut options = row![
            link("文件", Action::Files(files::FileAction::Pick)),
            link("粘贴图片", Action::Files(files::FileAction::Paste(false))),
            link(
                if markdown {
                    "关闭 Markdown"
                } else {
                    "Markdown"
                },
                Action::Format
            )
        ]
        .spacing(6);
        if matches!(access, Access::Group | Access::ChannelOwner) {
            options = options.push(link("发起投票", Action::Show(Dialog::Poll)));
        }
        if self.can_mention_all() {
            let active = draft.is_some_and(|d| d.mention_all);
            options = options.push(link(
                if active { "取消 @全员" } else { "@全员" },
                Action::MentionAll,
            ));
        }
        options.wrap().into()
    }

    fn reactions_menu(&self) -> Ui<'static> {
        let mut options = row![].spacing(6);
        for emoji in ["👍", "❤️", "😂", "😮", "😢", "🎉", ""] {
            options = options.push(rpc(
                if emoji.is_empty() { "取消回应" } else { emoji },
                "set_message_reaction",
                json!({"conversation":self.timeline.id,"message":self.timeline.selected,"emoji":emoji}),
            ));
        }
        options.wrap().into()
    }

    fn message_menu(&self, m: &Value, access: Access) -> Ui<'static> {
        let mid = self.timeline.selected;
        let id = self.timeline.id;
        let manager = self.can_manage_group();
        let bookmark = match self.timeline.bookmark {
            Bookmark::Loading => hint("正在查询收藏状态…"),
            Bookmark::Unavailable => hint("收藏状态不可用"),
            Bookmark::Known(saved) => rpc(
                if saved { "取消收藏" } else { "收藏" },
                "set_message_bookmark",
                json!({"message":mid,"bookmarked":!saved}),
            ),
        };
        let mut options = row![bookmark].spacing(6);
        if !string(&m["text"]).is_empty() {
            options = options.push(link("选择文本", Action::Menu(Menu::Excerpt)));
        }
        if self.can_show_readers(m) {
            options = options.push(link("已读成员", Action::Menu(Menu::Readers)));
        }
        if m["content"] == "message" {
            options = options.push(link("多选", Action::ToggleSelection(mid)));
        }
        if !m["attachment"].is_null() {
            options = options.push(link(
                "另存为",
                Action::Files(files::FileAction::Download(mid, None)),
            ));
        }
        if manager {
            options = options.push(if self.conversation()["pinned_message"]["id"] == mid {
                link(
                    "取消置顶消息",
                    Action::Unpin {
                        room: id,
                        message: mid,
                    },
                )
            } else {
                rpc(
                    "置顶消息",
                    "pin_group_message",
                    json!({"conversation":id,"message":mid}),
                )
            });
        }
        if self.editable(m) {
            options = options.push(link("编辑", Action::Menu(Menu::Edit)));
        }
        if access.writable()
            && m["content"] == "poll"
            && m["poll"]["closed"] != true
            && (m["from"] == self.user || manager)
        {
            options = options.push(rpc(
                "结束投票",
                "close_poll",
                json!({"conversation":id,"message":mid}),
            ));
        }
        if access.writable() && m["from"] == self.user {
            options = options.push(danger(
                "撤回",
                "delete_message",
                json!({"conversation":id,"message":mid}),
            ));
        }
        let mut list = column![options.wrap()].spacing(6);
        if m["markdown"] == true {
            let blocks = chat_ui_media::rich_text::RichText::parse(string(&m["text"]), true).blocks;
            if !blocks.is_empty() {
                let mut actions = row![].spacing(6);
                for (i, code) in blocks.into_iter().enumerate() {
                    actions =
                        actions.push(link(format!("复制代码块 {}", i + 1), Action::Copy(code)));
                }
                list = list.push(
                    scrollable(actions)
                        .direction(scrollable::Direction::Horizontal(Default::default())),
                )
            }
        }
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_last_ignores_withdrawn_rows_but_never_skips_an_ineligible_sent_message() {
        let mut app = App {
            user: 2,
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9, "kind":"group"})];
        app.timeline.messages = vec![
            json!({"id":1,"from":2,"content":"message","text":"可编辑"}),
            json!({"id":2,"from":2,"deleted":true}),
            json!({"id":3,"from":1,"content":"message","text":"收到"}),
        ];
        let _ = app.update(Action::EditLast);
        assert_eq!(app.timeline.menu, Menu::Edit);
        assert_eq!(app.timeline.edit.text, "可编辑");
        let _ = app.update(Action::Escape);
        let _ = app.update(Action::Escape);
        app.timeline
            .messages
            .push(json!({"id":4,"from":2,"content":"message","forwarded_user":3}));
        let _ = app.update(Action::EditLast);
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert_eq!(app.timeline.selected, 0);
    }

    #[test]
    fn escape_first_clears_selection_and_reply_then_keeps_draft_and_reading_position() {
        let mut app = App {
            user: 2,
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 9;
        app.data.conversations = vec![json!({"id":9,"kind":"group"})];
        app.timeline.scrolled_up = true;
        app.timeline.top = Some(reading::Position { id: 3, offset: 8.0 });
        let _ = app.update(Action::Compose("明天见".into()));
        let _ = app.update(Action::Reply(3));
        let _ = app.update(Action::ToggleSelection(3));
        let _ = app.update(Action::Escape);
        assert!(app.timeline.selection.is_empty());
        assert_eq!(app.drafts[&9].reply_to, 3);
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 9);
        assert_eq!(app.drafts[&9].reply_to, 0);
        let draft = app.drafts[&9].clone();
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 0);
        assert_eq!(app.drafts[&9], draft);
        let _ = app.update(Action::Open(9, None));
        assert_eq!(app.editor.text(), "明天见");
        assert_eq!(app.timeline.restore.unwrap().id, 3);
        app.data.conversations[0] = json!({"id":9,"kind":"channel","speech_role":0});
        app.drafts.clear();
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.id, 0);
        assert!(app.drafts.is_empty());
    }

    #[test]
    fn excerpt_is_read_only_and_closes_when_the_source_is_retracted() {
        use iced::widget::text_editor::{Action as Change, Edit};
        let mut app = App::default();
        app.timeline.id = 7;
        app.timeline.messages = vec![json!({
            "id":10, "conversation":7, "markdown":true, "text":"**选中** 文字"
        })];
        let _ = app.update(Action::Context(10));
        let _ = app.update(Action::Menu(Menu::Excerpt));
        assert_eq!(app.timeline.excerpt.text(), "选中 文字");
        let _ = app.update(Action::Excerpt(Change::Edit(Edit::Insert('x'))));
        assert_eq!(app.timeline.excerpt.text(), "选中 文字");
        let _ = app.update(Action::Excerpt(Change::SelectAll));
        assert_eq!(
            app.timeline.excerpt.selection().as_deref(),
            Some("选中 文字")
        );
        let _ = app.update(Action::Events(vec![Event::Notification(
            "message_updated".into(),
            json!({"id":10,"conversation":7,"deleted":true}),
        )]));
        assert_eq!(app.timeline.menu, Menu::Closed);
    }

    #[test]
    fn readers_are_only_available_for_my_current_group_message() {
        let mut app = App {
            user: 1,
            ..Default::default()
        };
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        app.timeline.id = 7;
        app.timeline.messages = vec![
            json!({"id":10,"from":1,"conversation":7}),
            json!({"id":11,"from":2,"conversation":7}),
        ];
        app.data.members = vec![json!({"id":2,"joined_message_id":0})];
        let _ = app.update(Action::Context(10));
        let _ = app.update(Action::Menu(Menu::Readers));
        assert_eq!(app.timeline.menu, Menu::Message);
        app.data.members_room = 7;
        let _ = app.update(Action::Context(11));
        let _ = app.update(Action::Menu(Menu::Readers));
        assert_eq!(app.timeline.menu, Menu::Message);
        let _ = app.update(Action::Context(10));
        for kind in ["direct", "channel"] {
            app.data.conversations[0]["kind"] = kind.into();
            let _ = app.update(Action::Menu(Menu::Readers));
            assert_eq!(app.timeline.menu, Menu::Message);
        }
        app.data.conversations[0]["kind"] = "group".into();
        let _ = app.update(Action::Menu(Menu::Readers));
        assert_eq!(app.timeline.menu, Menu::Readers);
        let _ = app.update(Action::Events(vec![Event::Notification(
            "message_updated".into(),
            json!({"id":10,"conversation":7,"deleted":true}),
        )]));
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert_eq!(app.timeline.selected, 0);
    }

    #[test]
    fn context_actions_keep_their_target_and_escape_dismisses_one_layer() {
        let mut app = App::default();
        app.timeline.messages = vec![
            json!({"id": 17, "text": "原文", "content": "message"}),
            json!({"id": 18, "deleted": true}),
        ];
        let _ = app.update(Action::Select(17));
        let _ = app.update(Action::Context(17));
        assert_eq!(app.timeline.selected, 17);
        assert_eq!(app.timeline.menu, Menu::Message);
        let _ = app.update(Action::Menu(Menu::Edit));
        assert_eq!(app.timeline.edit.text, "原文");
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.menu, Menu::Closed);
        assert_eq!(app.timeline.selected, 17);
        let _ = app.update(Action::Escape);
        assert_eq!(app.timeline.selected, 0);
        for id in [18, 19] {
            let _ = app.update(Action::Context(id));
            assert_eq!(app.timeline.selected, 0);
        }
    }
}
