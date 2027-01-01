//! 聊天标题栏，以及它下面的连接提示、置顶消息和状态说明。
use super::*;
use crate::kit::{Face, Look, Size, Status};
use iced::{border, widget::column};

impl App {
    /// 右侧聊天区的宽度，用来决定文字在哪里省略。
    pub(super) fn chat_width(&self) -> f32 {
        self.window.width - f32::from(self.skin().metrics.sidebar.width) - 1.
    }

    pub(super) fn chat_header(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().chat;
        let side = f32::from(kit.metrics().message.side_margin);
        let c = self.conversation();
        let access = Access::of(c);
        let gap = f32::from(sizes.header_spacing);
        let details = if access == Access::Direct {
            Dialog::User(number(&c["user"]))
        } else {
            Dialog::Room(self.timeline.id)
        };
        let avatar = kit::press(
            container(self.header_avatar(c, access)).center(f32::from(sizes.title_button)),
        )
        .on_press(Action::Show(details))
        .paint(move |status, focused| {
            let colors = kit.colors();
            let hovered = matches!(status, Status::Hovered | Status::Pressed);
            Face {
                background: hovered.then(|| rgb(colors.canvas_hover).into()),
                border: border::rounded(kit.metrics().radius.large)
                    .width(1)
                    .color(if focused {
                        rgb(colors.focus)
                    } else {
                        iced::Color::TRANSPARENT
                    }),
                ..Face::default()
            }
        });
        let topic_width = kit.width("发起话题", Size::Body, kit.regular_font()) + 36.;
        let topic = (access == Access::Group && self.can_post_to(self.timeline.id)).then(|| {
            kit.button("发起话题", Look::Plain)
                .width(topic_width)
                .on_press(Action::Show(Dialog::Topic(0)))
        });
        let width = self.chat_width()
            - if topic.is_some() {
                topic_width + gap
            } else {
                0.
            }
            - side
            - SIDE
            - 2. * gap
            - f32::from(sizes.title_button + sizes.search_button);
        let title = if c.is_null() { "聊天记录" } else { name(c) };
        let title = kit.elide(title, Size::Large, kit.semibold_font(), width);
        let status = kit.elide(
            &self.chat_status(c, access),
            Size::Meta,
            kit.regular_font(),
            width,
        );
        let titles = column![kit.semibold(title, Size::Large)]
            .push((!status.is_empty()).then(|| kit.secondary(status, Size::Meta)));
        let search = self.bar_tool(
            kit::icon!("search"),
            sizes.search_button,
            kit.metrics().icon.toolbar,
            kit.colors().toolbar_icon,
            "当前会话搜索 (Ctrl+F)",
            self.connected.then_some(Action::Search(true)),
        );
        self.header(
            container(
                row![kit.tooltip(avatar, "查看资料"), titles, space::horizontal(),]
                    .push(topic)
                    .push(search)
                    .spacing(gap)
                    .align_y(Center),
            )
            .padding(iced::Padding::ZERO.left(side).right(SIDE)),
        )
    }

    fn header_avatar(&self, c: &Value, access: Access) -> Ui<'_> {
        let size = self.skin().metrics.chat.title_icon;
        let username = string(&c["username"]);
        let username = if username.is_empty() {
            name(c)
        } else {
            username
        };
        if access == Access::Group {
            self.room_avatar(c, size)
        } else if access.channel() {
            self.initial_avatar(username, None, size)
        } else {
            self.avatar_sized(username, number(&c["user"]), false, size)
        }
    }

    fn chat_status(&self, c: &Value, access: Access) -> String {
        let id = self.timeline.id;
        let members = number(&c["member_count"]);
        let group = access == Access::Group;
        if let Some(typing) = self.timeline.typing.status(group) {
            typing
        } else if access.channel() {
            format!("频道 #{id} · {} 位订阅者", members.saturating_sub(1).max(0))
        } else if group {
            format!("{members} 位成员")
        } else if self.data.presence.is_online(number(&c["user"])) {
            "在线".into()
        } else {
            String::new()
        }
    }

    /// 标题栏上的图标按钮，不可用时图标变淡。
    pub(super) fn bar_tool<'a>(
        &self,
        icon: kit::Glyph,
        side: u16,
        icon_side: u16,
        color: chat_theme::Rgb,
        hint: &'a str,
        action: Option<Action>,
    ) -> Ui<'a> {
        let kit = self.kit();
        let color = kit.icon_ink(color, action.is_some());
        let glyph = kit.glyph(icon, icon_side, rgb(color));
        kit.tooltip(
            kit::press(container(glyph).center(f32::from(side)))
                .on_press_maybe(action)
                .look(kit, Look::Navigation),
            hint,
        )
    }

    pub(super) fn connection_pill(&self) -> Option<Ui<'_>> {
        let retry = matches!(self.connection, Connection::Waiting { .. });
        let label = match self.connection {
            Connection::Online => return None,
            Connection::Connecting => "正在连接…".to_owned(),
            Connection::Restoring => "正在恢复会话…".to_owned(),
            Connection::Restored => "已重新连接".to_owned(),
            Connection::Waiting { seconds } => {
                format!("连接中断，{seconds} 秒后重连 · 立即重试")
            }
        };
        let kit = self.kit();
        let pill = kit::press(container(kit.text(label, Size::Small)).center_y(PILL))
            .padding([0, 15])
            .on_press_maybe(retry.then_some(Action::Reconnect))
            .paint(move |status, _| {
                let c = kit.colors();
                let shape = border::rounded(kit.metrics().radius.status_pill);
                let (background, text, border) = if !retry {
                    (c.canvas_hover, c.text_secondary, shape)
                } else if status == Status::Idle {
                    (c.danger_soft, c.danger, shape)
                } else {
                    let edge = shape.width(1).color(rgb(c.danger));
                    (c.danger_soft, c.danger_hover, edge)
                };
                Face {
                    background: Some(rgb(background).into()),
                    text: Some(rgb(text)),
                    border,
                    ..Face::default()
                }
            });
        Some(container(pill).center_x(Fill).into())
    }

    pub(super) fn pinned_bar(&self, c: &Value) -> Option<Ui<'_>> {
        let pin = &c["pinned_message"];
        let message = pin["id"].as_i64()?;
        if Access::of(c) != Access::Group {
            return None;
        }
        let kit = self.kit();
        let room = self.timeline.id;
        let contact = find(items(&self.data.contacts["users"]), number(&pin["from"]));
        let remark = string(&contact["remark"]);
        let author = if remark.is_empty() { name(pin) } else { remark };
        let label = chat_client::pinned_summary(author, string(&pin["text"]));
        let manager = self.can_manage_group();
        let unpin_height = f32::from(kit.metrics().control.button) + UNPIN_EXTRA;
        let margins = crate::view::margins(kit.metrics().chat.pinned_margins);
        let unpin = manager.then(|| {
            let unpin = Action::Unpin { room, message };
            kit.button(UNPIN, Look::Plain)
                .height(unpin_height)
                .padding([0., UNPIN_PADDING])
                .on_press(unpin)
        });
        let mut width = self.chat_width() - margins.left - margins.right - ACCENT - 20.;
        if manager {
            width -= kit.width(UNPIN, Size::Body, kit.regular_font())
                + 2. * (UNPIN_PADDING + 1.)
                + PIN_GAP;
        }
        let label = kit.elide(&label, Size::Body, kit.regular_font(), width);
        let ink = if self.connected {
            kit.colors().text_secondary
        } else {
            kit.colors().text_muted
        };
        let accent = rgb(kit.colors().accent);
        let jump = kit::press(row![
            container(space::vertical())
                .width(ACCENT)
                .height(Fill)
                .style(move |_| container::background(accent)),
            container(kit.tinted(label, Size::Body, ink))
                .padding([0, 10])
                .center_y(Fill)
        ])
        .width(Fill)
        .height(Fill)
        .on_press_maybe(self.connected.then_some(Action::Open(room, Some(message))))
        .paint(move |status, _| Face {
            background: matches!(status, Status::Hovered | Status::Pressed)
                .then(|| rgb(kit.colors().canvas_hover).into()),
            ..Face::default()
        });
        let height = if manager {
            unpin_height.max(PINNED)
        } else {
            PINNED
        };
        let bar = row![jump].push(unpin).spacing(PIN_GAP).align_y(Center);
        Some(self.strip(container(bar).padding(margins), height))
    }

    pub(super) fn status_line(&self) -> Option<Ui<'_>> {
        let kit = self.kit();
        (!self.timeline.status.is_empty()).then(|| {
            container(kit.muted(&self.timeline.status, Size::Body).align_x(Center))
                .center_x(Fill)
                .padding(crate::view::margins(kit.metrics().chat.status_margins))
                .into()
        })
    }
}

const SIDE: f32 = 16.;
const PILL: f32 = 29.;
const ACCENT: f32 = 3.;
const PIN_GAP: f32 = 6.;
/// 置顶消息按钮的最小高度，各主题相同。
const PINNED: f32 = 32.;
/// 工具按钮在样式的最小高度之外多出的高度。
const UNPIN_EXTRA: f32 = 5.;
/// 工具按钮在样式的内边距之外，两侧还各留一个空格。
const UNPIN_PADDING: f32 = 17.;
const UNPIN: &str = "取消置顶消息";
