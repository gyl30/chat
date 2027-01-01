use super::*;
use crate::kit::{Face, Popup, Size, Status, icon};
use chat_client::Posting;
use iced::widget::{column, container, row, space};

/// 回复栏中引用的内容：语音带时长，其他附件用文件名。
fn quoted_text(message: &Value) -> String {
    let file = &message["attachment"];
    if file["voice"].is_object() {
        return chat_client::conversation_preview(message);
    }
    let value = if file.is_object() {
        &file["filename"]
    } else {
        &message["text"]
    };
    chat_client::utf16_prefix(string(value), 80).replace(['\r', '\n', '\t'], " ")
}

/// 输入框还能正常使用的最小宽度，再窄时工具换到第二行。
const NARROW_FIELD: f32 = 76.;

impl App {
    /// 输入栏里的图标按钮。
    pub(crate) fn compose_tool<'a>(
        &self,
        icon: kit::Glyph,
        hint: &'a str,
        enabled: bool,
        action: impl Fn(kit::Spot) -> Action + 'a,
    ) -> Ui<'a> {
        let color = self.kit().colors().toolbar_icon;
        self.tinted_tool(icon, color, hint, enabled, action)
    }

    fn tinted_tool<'a>(
        &self,
        icon: kit::Glyph,
        color: chat_theme::Rgb,
        hint: impl Into<std::borrow::Cow<'a, str>>,
        enabled: bool,
        action: impl Fn(kit::Spot) -> Action + 'a,
    ) -> Ui<'a> {
        let button = self.tool_button(icon, color, enabled.then_some(action));
        self.kit().tooltip(button, hint)
    }

    fn tool_button<'a>(
        &self,
        icon: kit::Glyph,
        color: chat_theme::Rgb,
        action: Option<impl Fn(kit::Spot) -> Action + 'a>,
    ) -> kit::Press<'a> {
        let kit = self.kit();
        let sizes = &kit.metrics().compose;
        // Qt 的发送按钮单独指定了禁用图标，其他图标由控件样式着色。
        let ink = if action.is_none() && icon == icon!("send") {
            kit.colors().text_muted
        } else {
            kit.icon_ink(color, action.is_some())
        };
        let glyph = kit.glyph(icon, kit.metrics().icon.toolbar, rgb(ink));
        let button = kit::press(
            container(glyph)
                .center_x(f32::from(sizes.button_width))
                .center_y(f32::from(sizes.button_height)),
        )
        .opened(self.opened())
        .look(kit, kit::Look::Compose)
        .skip_focus();
        match action {
            Some(action) => button.on_press_at(action),
            None => button,
        }
    }

    /// 输入栏里可以保持按下的文字按钮。
    fn compose_toggle<'a>(&self, content: Ui<'a>, on: bool, action: Action) -> kit::Press<'a> {
        let colors = self.kit().colors();
        let radius = self.skin().metrics.radius.medium;
        kit::press(content)
            .skip_focus()
            .on_press(action)
            .paint(move |status, focused| {
                let pressed = on || status == Status::Pressed;
                let background = match status {
                    Status::Hovered => Some(colors.subtle),
                    _ => pressed.then_some(colors.selected),
                };
                let edge = if focused {
                    Some(colors.focus)
                } else {
                    pressed.then_some(colors.accent)
                };
                Face {
                    background: background.map(|color| rgb(color).into()),
                    border: iced::border::rounded(radius)
                        .width(1)
                        .color(edge.map_or(iced::Color::TRANSPARENT, rgb)),
                    ..Face::default()
                }
            })
    }

    fn compose_label<'a>(&self, label: &'a str) -> iced::widget::Text<'a> {
        use appearance::Preference::*;
        let kit = self.kit();
        let color = match kit.mode {
            Xp | Platinum | Aqua => kit.colors().toolbar_icon,
            _ => kit.colors().text,
        };
        kit.semibold(label, Size::Body).color(rgb(color))
    }

    fn emoji_button(&self, enabled: bool) -> Ui<'_> {
        let tab = self.recent_emoji.first_tab();
        self.compose_tool(icon!("emoji"), "表情", enabled, move |spot| {
            Action::Panel(kit::PanelEvent::Toggle(Panel::Emoji(tab), spot.bounds))
        })
    }

    /// 输入栏和它上方的每一条都有自己的底色和上边框。
    fn compose_strip<'a>(&self, content: Ui<'a>, padding: iced::Padding) -> Ui<'a> {
        use appearance::Preference::*;
        let kit = self.kit();
        let colors = kit.colors();
        let line = match kit.mode {
            Xp => iced::Color::WHITE,
            Aqua => iced::color!(0x8f8f8f),
            Platinum => iced::color!(0x777777),
            _ => rgb(colors.border),
        };
        let edge = container(space::horizontal().height(1))
            .width(Fill)
            .style(move |_| container::background(line));
        let bar = container(content).width(Fill).padding(padding);
        container(column![edge, bar])
            .style(move |_| {
                if kit.mode == Aqua {
                    container::background(
                        iced::gradient::Linear::new(iced::Degrees(180.))
                            .add_stop(0., iced::color!(0xe6e6e6))
                            .add_stop(1., iced::color!(0xd2d2d2)),
                    )
                } else {
                    container::background(rgb(colors.panel))
                }
            })
            .into()
    }

    fn notice_strip(&self, notice: String) -> Ui<'_> {
        let kit = self.kit();
        let colors = kit.colors();
        let edge = container(space::horizontal().height(1))
            .style(move |_| container::background(rgb(colors.border)));
        let text = kit
            .text(notice, Size::Body)
            .line_height(iced::Pixels(kit::Kit::wrapped_line(kit.px(Size::Body))));
        let top = if kit.px(Size::Body) <= 12. { 4. } else { 3. };
        let padding = iced::Padding::new(15.).top(top).bottom(8. - top);
        container(column![edge, container(text).padding(padding)])
            .width(Fill)
            .style(move |_| container::background(rgb(colors.panel)))
            .into()
    }

    fn reply_strip(&self, message: i64) -> Ui<'_> {
        let kit = self.kit();
        let colors = kit.colors();
        let sizes = &kit.metrics().compose;
        let mut quoted = find(&self.timeline.messages, message);
        if quoted.is_null() {
            quoted = self.records.topic.message(self.timeline.id, message);
        }
        let label = if quoted.is_null() {
            "回复一条消息".to_owned()
        } else {
            let text = quoted_text(quoted);
            format!("回复 {}：{text}", name(quoted))
        };
        let [left, _, right, _] = sizes.reply_margins.map(f32::from);
        let room = self.window.width
            - f32::from(kit.metrics().sidebar.width)
            - left
            - right
            - f32::from(sizes.reply_button)
            - 25.;
        let label = kit.elide(&label, Size::Body, kit.regular_font(), room);
        let preview = kit
            .secondary(label, Size::Body)
            .wrapping(iced::widget::text::Wrapping::None)
            .width(Fill);
        let bar = container(space::vertical().width(3).height(Fill))
            .style(move |_| container::background(rgb(colors.accent)));
        let close = kit.tool(
            icon!("close"),
            sizes.reply_button,
            sizes.reply_icon,
            kit::Look::Compose,
            "取消回复 (Esc)",
            Some(Action::Reply(0)),
        );
        let quote = row![bar, container(preview).padding([2, 0])]
            .spacing(13)
            .align_y(Center)
            .height(f32::from(sizes.reply_button));
        self.compose_strip(
            row![quote, close].align_y(Center).spacing(8).into(),
            margins(sizes.reply_margins),
        )
    }

    fn record_strip(&self) -> Ui<'_> {
        let kit = self.kit();
        let colors = kit.colors();
        let sizes = &kit.metrics().compose;
        let spacing = f32::from(sizes.field_spacing);
        let seconds = self.media.recorded() / 1000;
        let dot = container(space::horizontal().width(10).height(10)).style(move |_| {
            container::background(rgb(colors.danger)).border(iced::border::rounded(5))
        });
        let media = |action: media::MediaAction| move |_| Action::Media(action.clone());
        let bar = row![
            space::horizontal().width(spacing * 2.),
            dot,
            kit.text(format!("{}:{:02}", seconds / 60, seconds % 60), Size::Body),
            kit.secondary("正在录音…", Size::Body).width(Fill),
            self.compose_tool(
                icon!("close"),
                "取消录音",
                true,
                media(media::MediaAction::Stop)
            ),
            self.tinted_tool(
                icon!("send"),
                colors.accent,
                "发送语音",
                true,
                media(media::MediaAction::Submit)
            ),
        ]
        .spacing(spacing)
        .align_y(Center)
        .height(f32::from(sizes.field_min_height));
        self.compose_strip(bar.into(), margins(sizes.rows_margins))
    }

    fn attach_button(&self, access: Access, enabled: bool) -> Ui<'_> {
        let icon = icon!("attach");
        if !matches!(access, Access::Group | Access::ChannelOwner) {
            return self.compose_tool(icon, "选择文件", enabled, |_| {
                Action::Files(files::FileAction::Pick)
            });
        }
        let open = move |spot| Popup::below(spot, attach::entries(access));
        let button = self
            .tool_button(
                icon,
                self.kit().colors().toolbar_icon,
                enabled.then_some(open),
            )
            .on_hover(|spot| Action::Attach(AttachAction::Hover(spot)));
        self.kit().tooltip(button, "附件")
    }

    fn input_strip(&self, draft: &Draft, posting: Posting) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().compose;
        let id = self.timeline.id;
        let access = self.access(id);
        let allowed = self.connected && posting.writable();
        let side = f32::from(sizes.button_width);
        let gap = f32::from(sizes.input_spacing);

        let field = row![self.attach_button(access, allowed), self.editor()]
            .width(Fill)
            .align_y(Center)
            .spacing(f32::from(sizes.field_spacing));
        let mut tools = vec![
            self.compose_tool(icon!("screenshot"), "截图", allowed, |_| {
                Action::StartCapture
            }),
        ];
        let mut tools_width = 4. * side + 3. * gap;
        if access == Access::Group {
            tools.push(self.compose_tool(icon!("at"), "提及成员", allowed, Action::StartMention));
            tools_width += side + gap;
            if draft.mention_all {
                let label = "@所有人 ×";
                let width = kit.width(label, Size::Body, kit.regular_font()) + 14.;
                let toggle = self
                    .compose_toggle(
                        self.compose_label(label).font(kit.regular_font()).into(),
                        true,
                        Action::MentionAll,
                    )
                    .padding([4, 7]);
                tools.push(toggle.into());
                tools_width += width + gap;
            }
        }
        let markdown = container(self.compose_label("MD"))
            .padding(iced::Padding::ZERO.bottom(2))
            .center_x(side)
            .center_y(f32::from(sizes.button_height));
        tools.push(kit.tooltip(
            self.compose_toggle(markdown.into(), draft.markdown, Action::Format),
            "使用 Markdown 格式发送",
        ));
        tools.push(self.emoji_button(posting.writable()));
        tools.push(if draft.text.is_empty() && self.files.strips.is_empty(id) {
            self.compose_tool(icon!("mic"), "录制语音", allowed, |_| {
                Action::Media(media::MediaAction::Record)
            })
        } else {
            let shortcut = if self.control_enter {
                "Ctrl+Enter"
            } else {
                "Enter"
            };
            self.tinted_tool(
                icon!("send"),
                kit.colors().accent,
                format!("发送消息 ({shortcut})"),
                posting.writable(),
                |_| Action::Send,
            )
        });
        let tools = row(tools).align_y(Center).spacing(gap);
        let [left, _, right, _] = sizes.rows_margins.map(f32::from);
        let spacing = f32::from(sizes.rows_spacing);
        let available =
            self.window.width - f32::from(kit.metrics().sidebar.width) - 1. - left - right;
        let needed = side + f32::from(sizes.field_spacing) + NARROW_FIELD + spacing + tools_width;
        let bar: Ui<'_> = if needed > available {
            column![field, row![space::horizontal(), tools]]
                .spacing(spacing)
                .into()
        } else {
            row![field, tools].align_y(Center).spacing(spacing).into()
        };
        self.compose_strip(bar, margins(sizes.rows_margins))
    }

    pub(super) fn compose(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().compose;
        let id = self.timeline.id;
        let empty = Draft::default();
        let draft = self.drafts.get(&id).unwrap_or(&empty);
        let posting = self.posting(self.conversation());
        // 每一条固定占一个位置，出现或消失时输入框保持焦点。
        let mut strips = iced::widget::keyed::Column::new();
        if draft.reply_to != 0 {
            strips = strips.push("reply", self.reply_strip(draft.reply_to));
        }
        if let Some(reason) = self.posting_reason(id) {
            let notice = if posting == Posting::Blocked {
                format!("{reason}，无法发送消息。可在对方资料页或“设置 › 黑名单”中取消拉黑")
            } else {
                reason
            };
            strips = strips.push("notice", self.notice_strip(notice));
        }
        if let Some(pictures) = self.picture_strip() {
            strips = strips.push(
                "images",
                self.compose_strip(pictures, margins(sizes.images_margins)),
            );
        }
        if self.media.recording() {
            strips = strips.push("record", self.record_strip());
        } else if posting != Posting::Subscriber {
            let commands = self.bot_commands();
            if !commands.is_empty() {
                let mut menu = column![].spacing(4);
                for group in commands.chunks(3) {
                    let mut choices = row![].spacing(4);
                    for item in group {
                        let button = kit
                            .button(item.command, crate::kit::Look::Plain)
                            .on_press(Action::CompleteCommand(item.text.clone()));
                        choices = choices.push(kit.tooltip(button, item.hint));
                    }
                    menu = menu.push(choices);
                }
                strips = strips.push(
                    "commands",
                    self.compose_strip(menu.into(), iced::Padding::from([5., 10.])),
                );
            }
            strips = strips.push("input", self.input_strip(draft, posting));
        }
        strips.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_preview_respects_the_utf16_limit_without_splitting_emoji() {
        let text = "字".repeat(75);
        let exact = format!("{text}👩‍💻");
        assert_eq!(quoted_text(&json!({"text":format!("{exact}尾")})), exact);
        let prefix = format!("{text}字");
        assert_eq!(quoted_text(&json!({"text":format!("{prefix}👩‍💻")})), prefix);
    }

    #[test]
    fn replies_quote_the_file_name_text_or_voice_length() {
        let file = json!({"text":"", "attachment":{"filename":"说明.pdf"}, "caption":"请看"});
        assert_eq!(quoted_text(&file), "说明.pdf");
        assert_eq!(
            quoted_text(&json!({"text":"第一行\n第二行"})),
            "第一行 第二行"
        );
        let voice = json!({"attachment":{"filename":"a.m4a","voice":{"duration_ms":6000}}});
        assert_eq!(quoted_text(&voice), "[语音] 0:06");
    }
}
