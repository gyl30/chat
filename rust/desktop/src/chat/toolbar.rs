use super::*;
use iced::widget::column;

impl App {
    /// 输入栏里的图标按钮。`lit` 表示它打开的面板还在，保持悬停时的底色。
    pub(crate) fn compose_tool<'a>(
        &self,
        icon: kit::Glyph,
        hint: &'a str,
        enabled: bool,
        lit: bool,
        action: impl Fn(kit::Spot) -> Action + 'a,
    ) -> Ui<'a> {
        let kit = self.kit();
        let colors = kit.colors();
        let sizes = &kit.metrics().compose;
        let ink = if enabled {
            colors.toolbar_icon
        } else {
            colors.text_muted
        };
        let glyph = kit.glyph(icon, kit.metrics().icon.toolbar, rgb(ink));
        let mut button = kit::press(
            container(glyph)
                .center_x(f32::from(sizes.button_width))
                .center_y(f32::from(sizes.button_height)),
        )
        .paint(move |status, focused| {
            let status = if lit { kit::Status::Hovered } else { status };
            kit.face(kit::Look::Compose, status, focused)
        });
        if enabled {
            button = button.on_press_at(action);
        }
        kit.tooltip(button, hint)
    }

    fn emoji_button(&self) -> Ui<'_> {
        let tab = self.recent_emoji.first_tab();
        let lit = matches!(&self.floating, Some(open) if matches!(open.panel, Panel::Emoji(_)));
        self.compose_tool(kit::icon!("emoji"), "表情", true, lit, move |spot| {
            Action::Panel(kit::PanelEvent::Toggle(Panel::Emoji(tab), spot.bounds))
        })
    }

    pub(super) fn compose(&self, group: bool) -> Ui<'_> {
        if self.media.recording() {
            return self.media_tools();
        }
        let id = self.timeline.id;
        let empty = Draft::default();
        let draft = self.drafts.get(&id).unwrap_or(&empty);
        let posting = self.posting(self.conversation());
        if posting == chat_client::Posting::Blocked {
            return container(hint("已拉黑对方，取消拉黑后可发送消息"))
                .padding(14)
                .center_x(Fill)
                .into();
        }
        let mut box_ = iced::widget::keyed::Column::new().spacing(5);
        if !posting.writable() {
            box_ = box_.push("muted", hint("当前已被禁言，解除后可发送消息"));
        }
        if draft.reply_to != 0 {
            let m = find(&self.timeline.messages, draft.reply_to);
            box_ = box_.push(
                "reply",
                row![
                    hint(format!(
                        "回复　{}　{}",
                        name(m),
                        clip(string(&m["text"]), 34)
                    )),
                    space::horizontal(),
                    link("取消回复", Action::Reply(0))
                ]
                .align_y(Center),
            );
        }
        if self.files.staging() {
            box_ = box_.push("preview", self.files.preview(draft));
            if !self.files.pictures_only() {
                return container(box_)
                    .padding(10)
                    .style(|theme| panel(surface(theme), 14.))
                    .into();
            }
        }
        if group && let Some(mentions) = self.mentions() {
            box_ = box_.push("mentions", mentions)
        }
        let metrics = &self.skin().metrics;
        let field = row![
            Icon::Attach.button("附件和更多操作", Action::Menu(Menu::Compose), metrics),
            self.editor(),
        ]
        .align_y(Center)
        .spacing(f32::from(metrics.compose.field_spacing));
        let mut tools = row![Icon::Capture.button("截图", Action::StartCapture, metrics)]
            .align_y(Center)
            .spacing(f32::from(metrics.compose.input_spacing));
        if group {
            tools = tools.push(if draft.mention_all {
                link("取消 @全员", Action::MentionAll)
            } else {
                Icon::Mention.button("提及成员", Action::StartMention, metrics)
            });
        }
        let enabled = draft.markdown;
        let markdown = button(
            container(text("MD").font(BOLD).size(f32::from(metrics.font.small)))
                .center(f32::from(metrics.compose.button_width)),
        )
        .padding(0)
        .style(move |theme, status| {
            if enabled {
                button::primary(theme, status)
            } else {
                button::Style {
                    text_color: rgb(skin(theme).colors.toolbar_icon),
                    ..button::text(theme, status)
                }
            }
        })
        .on_press(Action::Format);
        tools = tools.push(markdown).push(self.emoji_button()).push(
            if draft.text.is_empty() && !self.files.pictures_only() {
                self.media_tools()
            } else {
                let label = if self.access(id) == Access::ChannelOwner {
                    "发布"
                } else {
                    "发送"
                };
                if posting.writable() {
                    Icon::Send.button(label, Action::Send, metrics)
                } else {
                    space::horizontal().width(0).into()
                }
            },
        );
        let input = row![field, tools]
            .align_y(Center)
            .spacing(f32::from(metrics.compose.rows_spacing));
        let separator = container(space::horizontal()).height(1).style(|theme| {
            use appearance::Preference::*;
            container::background(match self.mode() {
                Xp => iced::Color::WHITE,
                Aqua => iced::color!(0x8f8f8f),
                Platinum => iced::color!(0x777777),
                _ => rgb(skin(theme).colors.border),
            })
        });
        let bar = container(box_.push("editor", input))
            .padding(margins(metrics.compose.rows_margins))
            .style(|theme| {
                if self.mode() == appearance::Preference::Aqua {
                    container::background(
                        iced::gradient::Linear::new(iced::Degrees(180.))
                            .add_stop(0., iced::color!(0xe6e6e6))
                            .add_stop(1., iced::color!(0xd2d2d2)),
                    )
                } else {
                    container::background(rgb(skin(theme).colors.panel))
                }
            });
        column![separator, bar].into()
    }
}
