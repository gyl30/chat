use super::*;
use chat_client::Receipt;
use iced::{
    Alignment::{End, Start},
    Color, Padding, border,
    widget::{column, stack, svg},
};

const GROUP_INTERVAL_MS: i64 = 5 * 60 * 1000;

fn channel_background(surface: Color, position: usize) -> Color {
    const TINTS: [u32; 7] = [
        0x3284eb, 0xeea029, 0x13ae87, 0x8e5ad7, 0x8ab638, 0x1ba9cf, 0xe85581,
    ];
    let tint = rgb(chat_theme::Rgb(TINTS[position % TINTS.len()]));
    let mix = |base: f32, tone: f32| base + (tone - base) * (20. / 255.);
    Color::from_rgb(
        mix(surface.r, tint.r),
        mix(surface.g, tint.g),
        mix(surface.b, tint.b),
    )
}

fn same_group(previous: &Value, current: &Value, new_day: bool, unread: bool) -> bool {
    let start = number(&previous["timestamp"]);
    let end = number(&current["timestamp"]);
    !new_day
        && !unread
        && start > 0
        && end >= start
        && end - start <= GROUP_INTERVAL_MS
        && previous["from"].is_number()
        && previous["from"] == current["from"]
        && previous["deleted"] != true
        && current["deleted"] != true
        && !current["reply"].is_object()
        && string(&current["forwarded_from"]).is_empty()
}

fn tail_width(metrics: &chat_theme::Message, mine: bool) -> u16 {
    metrics.tail_width + u16::from(!mine)
}

fn clock_width(font: &'static chat_theme::Font) -> iced::Length {
    use iced::advanced::{
        graphics::text::Paragraph,
        text::{self, Paragraph as _},
    };

    let digits = Paragraph::with_text(text::Text {
        content: "0123456789:",
        bounds: iced::Size::INFINITE,
        size: iced::Pixels(f32::from(font.small)),
        line_height: Default::default(),
        font: appearance::text_font(font),
        align_x: Default::default(),
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    });
    let Some(end) = digits.grapheme_position(0, 10) else {
        return iced::Length::Shrink;
    };
    let advance = end.x / 10.;
    let tabular = (1..10).all(|i| {
        digits
            .grapheme_position(0, i)
            .is_some_and(|pos| (pos.x - advance * i as f32).abs() < 0.01)
    });
    if tabular {
        let colon = digits.min_width() - end.x;
        iced::Length::Fixed((4. * advance + colon).round())
    } else {
        iced::Length::Shrink
    }
}

fn with_tail<'a>(
    bubble: Ui<'a>,
    metrics: &chat_theme::Message,
    mine: bool,
    color: iced::Color,
) -> Ui<'a> {
    let width = f32::from(tail_width(metrics, mine));
    let (path, padding, side) = if mine {
        (
            include_bytes!("outgoing.svg").as_slice(),
            Padding::ZERO.right(width),
            End,
        )
    } else {
        (
            include_bytes!("incoming.svg").as_slice(),
            Padding::ZERO.left(width),
            Start,
        )
    };
    let tail = svg(svg::Handle::from_memory(path))
        .width(width + 4.)
        .height(f32::from(metrics.tail_height) + 1.)
        .style(move |_, _| svg::Style { color: Some(color) });
    stack![
        container(bubble).padding(padding),
        container(tail).width(Fill).align_x(side).align_bottom(Fill)
    ]
    .into()
}

impl App {
    pub(super) fn history<'a>(
        &'a self,
        mut history: iced::widget::Column<'a, Action>,
        access: Access,
    ) -> iced::widget::Column<'a, Action> {
        let today = chrono::Local::now().date_naive();
        let metrics = &self.skin().metrics.message;
        let clock = clock_width(&self.skin().metrics.font);
        let mut messages = self
            .timeline
            .messages
            .iter()
            .map(|msg| {
                let day = chrono::DateTime::from_timestamp_millis(number(&msg["timestamp"]))
                    .map(|instant| instant.with_timezone(&chrono::Local).date_naive());
                let unread = Some(number(&msg["id"])) == self.timeline.first_unread;
                (msg, day, unread)
            })
            .enumerate()
            .peekable();
        let mut previous_day = None;
        let mut attached = false;
        while let Some((position, (msg, day, unread))) = messages.next() {
            let new_day = day != previous_day;
            if new_day && let Some(day) = day {
                let label = if today == day {
                    "今天".to_owned()
                } else {
                    day.format("%Y 年 %-m 月 %-d 日").to_string()
                };
                let height = f32::from(metrics.date_height);
                let pill = container(
                    text(label)
                        .size(f32::from(self.skin().metrics.font.meta))
                        .font(appearance::semibold(&self.skin().metrics.font))
                        .style(|t| text::Style {
                            color: Some(secondary(t)),
                        }),
                )
                .padding([0, 10])
                .center_y(height)
                .style(move |t| panel(rgb(skin(t).colors.day_pill), height / 2.));
                history = history.push(
                    container(pill).center_x(Fill).padding(
                        Padding::ZERO
                            .top(f32::from(metrics.date_margin_top))
                            .bottom(f32::from(metrics.date_margin_bottom)),
                    ),
                );
            }
            if unread {
                history = history.push(
                    container(hint("未读消息"))
                        .center_x(Fill)
                        .center_y(f32::from(metrics.date_height))
                        .style(|t| container::background(rgb(skin(t).colors.day_pill))),
                );
            }
            let continues = !access.channel()
                && messages
                    .peek()
                    .is_some_and(|(_, (next, next_day, boundary))| {
                        same_group(msg, next, day != *next_day, *boundary)
                    });
            history = history.push(self.bubble(msg, access, attached, continues, clock, position));
            attached = continues;
            previous_day = day;
        }
        history
    }

    fn bubble(
        &self,
        m: &Value,
        access: Access,
        attached: bool,
        continues: bool,
        clock: iced::Length,
        position: usize,
    ) -> Ui<'_> {
        let id = number(&m["id"]);
        let mine = m["from"] == self.user;
        let selected = self.timeline.selected == id
            || self.timeline.anchor == Some(id)
            || self.timeline.selection.contains(&id);
        let metrics = &self.skin().metrics.message;
        let font = &self.skin().metrics.font;
        let deleted = m["deleted"] == true;
        let channel = access.channel();
        let timestamp = (!channel).then(|| self.message_metadata(m, clock));
        let show_avatar = !channel && !continues && !deleted;
        let tail_width = if show_avatar {
            tail_width(metrics, mine)
        } else {
            0
        };
        let mut content = column![].spacing(4);
        if deleted {
            content = content
                .push(row![hint("消息已撤回"), timestamp].spacing(f32::from(metrics.time_gap)))
        } else {
            let mut inner = column![].spacing(f32::from(metrics.name_gap));
            if access == Access::Group && !mine && !attached {
                inner = inner.push(
                    text(name(m).to_owned())
                        .size(f32::from(font.body))
                        .line_height(text::LineHeight::Absolute(iced::Pixels(
                            (f32::from(font.body) * 1.4).ceil(),
                        )))
                        .font(appearance::semibold(font))
                        .style(|t| text::Style {
                            color: Some(rgb(skin(t).colors.message_sender)),
                        }),
                );
            }
            if let Some(mid) = m["reply"]["id"].as_i64() {
                inner = inner.push(link(
                    format!(
                        "↳ {}　{}",
                        name(&m["reply"]),
                        clip(string(&m["reply"]["text"]), 30)
                    ),
                    Action::Open(self.timeline.id, Some(mid)),
                ));
            }
            if !string(&m["forwarded_from"]).is_empty() {
                inner = inner.push(hint(format!("转发自 {}", string(&m["forwarded_from"]))))
            }
            let select = if self.timeline.selection.is_empty()
                && !self.modifiers.command()
                && !self.modifiers.shift()
            {
                Action::Select(id)
            } else if m["content"] == "message" {
                Action::ToggleSelection(id)
            } else {
                Action::ToggleSelection(0)
            };
            let message = links::Message {
                id,
                on_click: select.clone(),
            };
            let picture = self.picture(m, channel);
            let rendered: Ui<'_> = if picture.is_some() {
                message.plain(string(&m["caption"]), font)
            } else if let Some(markdown) = self.timeline.markdown.get(&id) {
                iced::widget::markdown::view_with(markdown, self.theme(), &message)
            } else if let Some(file) = m["attachment"]["filename"].as_str() {
                message.plain(&format!("附件　{file} {}", string(&m["caption"])), font)
            } else {
                message.plain(string(&m["text"]), font)
            };
            let inner = inner.push(picture);
            let colors = &self.skin().colors;
            let fill = rgb(if selected {
                colors.selected
            } else if mine {
                colors.bubble_out
            } else {
                colors.bubble_in
            });
            let bubble: Ui<'_> = if let Some(timestamp) = timestamp {
                let body = row![rendered, timestamp]
                    .spacing(f32::from(metrics.time_gap))
                    .align_y(End)
                    .wrap()
                    .vertical_spacing(2)
                    .align_x(End);
                self.chat_bubble(
                    inner.push(body).into(),
                    mine,
                    attached,
                    continues,
                    selected,
                    fill,
                )
            } else {
                inner.push(rendered).width(Fill).into()
            };
            let mut bubble = iced::widget::mouse_area(bubble)
                .on_press(select.clone())
                .on_right_press(Action::Context(id))
                .interaction(iced::mouse::Interaction::Pointer);
            if matches!(select, Action::Select(_)) {
                bubble = bubble.on_double_click(Action::DoubleClick(id));
            }
            content = content.push(if show_avatar {
                with_tail(bubble.into(), metrics, mine, fill)
            } else {
                bubble.into()
            });
            if m["attachment"].is_object()
                && let Some(tasks) = self.download_rows(id, None)
            {
                content = content.push(tasks);
            }
            if m["attachment"]["voice"].is_object() {
                content = content.push(self.voice(m));
            }
            if m["poll"].is_object() {
                content = content.push(self.ballot(id, &m["poll"]))
            }
            if m["content"] == "bundle" {
                content = content.push(rpc(
                    "查看合并记录",
                    "get_forwarded_messages",
                    json!({"conversation":self.timeline.id,"message":id}),
                ));
            }
            if let Some(reactions) = m["reactions"].as_array().filter(|a| !a.is_empty()) {
                content = content.push(hint(
                    reactions
                        .iter()
                        .map(|r| format!("{} {}", string(&r["emoji"]), items(&r["users"]).len()))
                        .collect::<Vec<_>>()
                        .join("　"),
                ));
            }
        }
        if channel {
            return container(self.channel_post(
                &m["timestamp"],
                content.into(),
                selected,
                position,
            ))
            .id(reading::bubble(id))
            .width(Fill)
            .into();
        }
        let align = if mine { End } else { Start };
        let body =
            container(content.align_x(align)).max_width(f32::from(metrics.max_width + tail_width));
        let body = container(body).width(Fill).align_x(align);
        let avatar: Ui<'_> = if show_avatar {
            self.avatar_sized(name(m), number(&m["from"]), false, metrics.avatar)
        } else {
            space::horizontal().width(f32::from(metrics.avatar)).into()
        };
        let line = if mine {
            row![body, avatar]
        } else {
            row![avatar, body]
        };
        let top = if attached {
            metrics.margin_top_attached
        } else {
            metrics.margin_top
        };
        container(
            line.align_y(End)
                .spacing(f32::from(metrics.avatar_skip - metrics.avatar - tail_width)),
        )
        .padding(
            Padding::ZERO
                .top(f32::from(top))
                .bottom(f32::from(metrics.margin_bottom)),
        )
        .id(reading::bubble(id))
        .width(Fill)
        .into()
    }

    fn message_metadata(&self, m: &Value, clock: iced::Length) -> Ui<'static> {
        let id = number(&m["id"]);
        let mine = m["from"] == self.user;
        let deleted = m["deleted"] == true;
        let font = &self.skin().metrics.font;
        let mut label = date(&m["timestamp"], "%H:%M");
        if number(&m["edited_at"]) > 0 && !deleted {
            label = format!("已编辑 {label}")
        }
        let timestamp = if label.len() == "00:00".len() {
            text(label).width(clock).wrapping(text::Wrapping::None)
        } else {
            text(label)
        };
        let timestamp = timestamp
            .font(appearance::text_font(font))
            .size(f32::from(font.small))
            .style(|t| text::Style {
                color: Some(rgb(skin(t).colors.message_muted)),
            });
        let mut timestamp = row![timestamp].align_y(Center).spacing(3);
        if let Some(receipt) = self.timeline.receipts.status(id, mine, deleted) {
            let (path, color) = match receipt {
                Receipt::Sent => (
                    include_bytes!("sent.svg").as_slice(),
                    self.skin().colors.message_muted,
                ),
                Receipt::Read => (
                    include_bytes!("read.svg").as_slice(),
                    self.skin().colors.read,
                ),
            };
            timestamp = timestamp.push(
                svg(svg::Handle::from_memory(path))
                    .width(17)
                    .height(12)
                    .style(move |_, _| svg::Style {
                        color: Some(rgb(color)),
                    }),
            );
        }
        timestamp.into()
    }

    fn chat_bubble<'a>(
        &self,
        contents: Ui<'a>,
        mine: bool,
        attached: bool,
        continues: bool,
        selected: bool,
        fill: iced::Color,
    ) -> Ui<'a> {
        let metrics = &self.skin().metrics.message;
        let corner = |joined| {
            if joined {
                f32::from(metrics.attached_radius)
            } else {
                f32::from(metrics.radius)
            }
        };
        let radius = border::radius(f32::from(metrics.radius));
        let radius = if mine {
            radius
                .top_right(corner(attached))
                .bottom_right(corner(continues))
        } else {
            radius
                .top_left(corner(attached))
                .bottom_left(corner(continues))
        };
        let mut contents = row![contents];
        if !continues {
            let padding = u16::from(metrics.padding_vertical) * 2;
            contents = contents
                .push(space::vertical().height(f32::from(metrics.avatar.saturating_sub(padding))));
        }
        let bubble = container(contents)
            .padding([
                u16::from(metrics.padding_vertical),
                u16::from(metrics.padding_horizontal),
            ])
            .style(move |theme: &Theme| container::Style {
                background: Some(fill.into()),
                text_color: Some(theme.palette().text),
                border: border::rounded(radius)
                    .width(if selected { 2 } else { 0 })
                    .color(rgb(skin(theme).colors.focus)),
                ..Default::default()
            });
        bubble.into()
    }

    fn channel_post<'a>(
        &self,
        time: &Value,
        content: Ui<'a>,
        selected: bool,
        position: usize,
    ) -> Ui<'a> {
        let font = &self.skin().metrics.font;
        let label = if time.is_null() {
            String::new()
        } else {
            date(time, "%H:%M")
        };
        let band = container(
            text(label)
                .font(appearance::semibold(font))
                .size(f32::from(font.meta))
                .style(|t| text::Style {
                    color: Some(secondary(t)),
                }),
        )
        .padding([8, 0])
        .center_x(Fill)
        .style(|t| container::background(rgb(skin(t).colors.canvas)));
        let body = container(content)
            .padding([14, 20])
            .width(Fill)
            .style(move |t| {
                let colors = &skin(t).colors;
                container::background(if selected {
                    rgb(colors.selected)
                } else {
                    channel_background(rgb(colors.surface), position)
                })
            });
        column![band, body].width(Fill).into()
    }

    /// 与送达后的自己消息占同一位置，确认时画面不会左右跳动。
    pub(super) fn pending_bubble(
        &self,
        pending: &chat_client::Pending,
        channel: bool,
        position: usize,
    ) -> Ui<'_> {
        let metrics = &self.skin().metrics.message;
        let font = &self.skin().metrics.font;
        let fill = rgb(self.skin().colors.bubble_out);
        let body = links::Message {
            id: -pending.id,
            on_click: Action::ToggleSelection(0),
        }
        .plain(
            &pending
                .text()
                .map_or_else(|| pending.preview(), str::to_owned),
            font,
        );
        let status = text(pending.status().to_owned())
            .font(appearance::text_font(font))
            .size(f32::from(font.small))
            .style(|t| text::Style {
                color: Some(rgb(skin(t).colors.message_muted)),
            });
        let mut content = if channel {
            column![body, status].spacing(4)
        } else {
            let bubble = container(
                row![body, status]
                    .spacing(f32::from(metrics.time_gap))
                    .align_y(End)
                    .wrap()
                    .vertical_spacing(2)
                    .align_x(End),
            )
            .padding([
                u16::from(metrics.padding_vertical),
                u16::from(metrics.padding_horizontal),
            ])
            .style(move |theme: &Theme| container::Style {
                background: Some(fill.into()),
                text_color: Some(theme.palette().text),
                border: border::rounded(f32::from(metrics.radius)),
                ..Default::default()
            });
            column![with_tail(bubble.into(), metrics, true, fill)]
                .spacing(4)
                .align_x(End)
        };
        let mut tools = row![].spacing(8);
        if self.can_retry_pending(pending) {
            tools = tools.push(link("重试", Action::Retry(pending.id)));
        }
        if pending.removable() {
            content = content.push(tools.push(link("移除", Action::Remove(pending.id))));
        }
        if channel {
            return self.channel_post(
                &Value::from(pending.created),
                content.into(),
                false,
                position,
            );
        }
        let tail = tail_width(metrics, true);
        let body = container(content).max_width(f32::from(metrics.max_width + tail));
        let mut sent = self.timeline.messages.iter().rev();
        let name = sent
            .find(|m| m["from"] == self.user)
            .map_or(self.account.username.as_str(), name);
        container(
            row![
                container(body).width(Fill).align_x(End),
                self.avatar_sized(name, self.user, false, metrics.avatar)
            ]
            .align_y(End)
            .spacing(f32::from(metrics.avatar_skip - metrics.avatar - tail)),
        )
        .padding(
            Padding::ZERO
                .top(f32::from(metrics.margin_top))
                .bottom(f32::from(metrics.margin_bottom)),
        )
        .width(Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn channel_band_and_content_span_the_view_for_both_roles() {
        use iced::{Font, Pixels, Renderer, Size, advanced::renderer::Headless};
        use iced_runtime::user_interface::{Cache, UserInterface};

        let app = App {
            user: 1,
            ..App::default()
        };
        let mut renderer = <Renderer as Headless>::new(Font::DEFAULT, Pixels(16.), None)
            .await
            .unwrap();
        let theme = app.theme();
        let mut render = |access, from, edited, width, position| {
            let msg = json!({"id":4,"from":from,"timestamp":1736942400000_i64,"content":"message",
                             "text":"Channel post · 频道正文","edited_at":edited});
            let post = app.bubble(&msg, access, false, false, iced::Length::Shrink, position);
            let mut ui = UserInterface::build(
                post,
                Size::new(width as f32, 120.),
                Cache::new(),
                &mut renderer,
            );
            ui.draw(
                &mut renderer,
                &theme,
                &Default::default(),
                iced::mouse::Cursor::Unavailable,
            );
            renderer.screenshot(Size::new(width, 120), 1., Color::TRANSPARENT)
        };
        for width in [360, 960] {
            let owner = render(Access::ChannelOwner, 1, 1234, width, 0);
            let subscriber = render(Access::Subscriber, 2, 0, width, 7);
            assert!(owner == subscriber);
            let backgrounds: std::collections::HashSet<_> = (0..7)
                .map(|position| {
                    let shot = render(Access::Subscriber, 2, 0, width, position);
                    let i = (44 * width * 4) as usize;
                    shot[i..i + 4].to_vec()
                })
                .collect();
            assert_eq!(backgrounds.len(), 7);
            let pixel = |x: u32, y: u32| {
                let i = ((y * width + x) * 4) as usize;
                &owner[i..i + 4]
            };
            for x in [0, width - 1] {
                assert_eq!(pixel(x, 10), rgb(app.skin().colors.canvas).into_rgba8());
                assert_eq!(pixel(x, 44), pixel(0, 44));
                assert_ne!(pixel(x, 44), rgb(app.skin().colors.surface).into_rgba8());
            }
        }
    }

    #[test]
    fn grouping_respects_sender_day_unread_time_and_context() {
        let first = json!({"from":7, "timestamp":1000});
        let next = json!({"from":7, "timestamp":301000});
        assert!(same_group(&first, &next, false, false));
        assert!(!same_group(&first, &next, true, false));
        assert!(!same_group(&first, &next, false, true));
        assert!(!same_group(&next, &first, false, false));
        for (key, value) in [
            ("from", json!(8)),
            ("timestamp", json!(301001)),
            ("reply", json!({"id":1})),
            ("deleted", json!(true)),
            ("forwarded_from", json!("alex")),
        ] {
            let mut separate = next.clone();
            separate[key] = value;
            assert!(!same_group(&first, &separate, false, false));
        }
    }
}
