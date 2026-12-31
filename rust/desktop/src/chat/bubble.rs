use super::*;
use chat_client::Receipt;
use iced::{
    Alignment::{End, Start},
    Padding, border,
    widget::{column, stack, svg},
};

const GROUP_INTERVAL_MS: i64 = 5 * 60 * 1000;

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

impl App {
    fn ballot(&self, id: i64, poll: &Value) -> Ui<'static> {
        use crate::records::{RecordAction, card::*};
        let card = self.poll_card(id, poll);
        let mut rows = column![hint(card.kind)].spacing(5);
        for option in &card.options {
            let mark = if option.mark == Mark::None {
                "○"
            } else {
                "✓"
            };
            rows = rows.push(if card.results {
                hint(format!("{}%　{} {mark}", option.percent, option.label))
            } else {
                link(
                    format!("{mark} {}", option.label),
                    Action::Record(RecordAction::Choose(id, option.position)),
                )
            });
        }
        rows.push(match card.footer {
            Footer::Results(label) => link(label, Action::Record(RecordAction::Open(id))),
            Footer::Submit(_) => link("投票", Action::Record(RecordAction::Submit(id))),
            Footer::Count(label, _) => hint(label),
        })
        .into()
    }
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
        group: bool,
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
            .peekable();
        let mut previous_day = None;
        let mut attached = false;
        while let Some((msg, day, unread)) = messages.next() {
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
            let continues = messages.peek().is_some_and(|(next, next_day, boundary)| {
                same_group(msg, next, day != *next_day, *boundary)
            });
            history = history.push(self.bubble(msg, group, attached, continues, clock));
            attached = continues;
            previous_day = day;
        }
        history
    }

    fn bubble(
        &self,
        m: &Value,
        group: bool,
        attached: bool,
        continues: bool,
        clock: iced::Length,
    ) -> Ui<'_> {
        let id = number(&m["id"]);
        let mine = m["from"] == self.user;
        let selected = self.timeline.selected == id
            || self.timeline.flash == id
            || self.timeline.selection.contains(&id);
        let metrics = &self.skin().metrics.message;
        let font = &self.skin().metrics.font;
        let deleted = m["deleted"] == true;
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
        let show_avatar = !continues && !deleted;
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
            if group && !mine && !attached {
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
            let picture = self.picture(m);
            let rendered: Ui<'_> = if picture.is_some() {
                message.plain(string(&m["caption"]), font)
            } else if let Some(markdown) = self.timeline.markdown.get(&id) {
                iced::widget::markdown::view_with(markdown, self.theme(), &message)
            } else if let Some(file) = m["attachment"]["filename"].as_str() {
                message.plain(&format!("附件　{file} {}", string(&m["caption"])), font)
            } else {
                message.plain(string(&m["text"]), font)
            };
            let body = row![rendered, timestamp]
                .spacing(f32::from(metrics.time_gap))
                .align_y(End)
                .wrap()
                .vertical_spacing(2)
                .align_x(End);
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
            let colors = &self.skin().colors;
            let fill = rgb(if selected {
                colors.selected
            } else if mine {
                colors.bubble_out
            } else {
                colors.bubble_in
            });
            let mut contents = row![inner.push(picture).push(body)];
            if show_avatar {
                let padding = u16::from(metrics.padding_vertical) * 2;
                contents = contents.push(
                    space::vertical().height(f32::from(metrics.avatar.saturating_sub(padding))),
                );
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
            if m["attachment"]["voice"].is_object() {
                content = content.push(self.voice(m));
            }
            if m["poll"].is_object() {
                content = content.push(self.ballot(id, &m["poll"]));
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

    /// 与送达后的自己消息占同一位置，确认时画面不会左右跳动。
    pub(super) fn outgoing_bubble(&self, file: files::state::Outgoing) -> Ui<'_> {
        let press = self.outgoing_action(&file);
        let menu = self.outgoing_menu(&file);
        let kit = self.kit();
        let detail = file.note.clone().unwrap_or_else(|| file.detail());
        let body = column![
            kit.text(file.name, kit::Size::Body),
            kit.secondary(detail, kit::Size::Meta)
        ];
        let bubble = kit::press(body)
            .padding(10)
            .on_press_maybe(press)
            .on_context(move |spot| kit::Popup::at_cursor(spot, menu.clone()));
        container(bubble).align_right(Fill).into()
    }

    pub(super) fn pending_bubble(&self, pending: &chat_client::Pending) -> Ui<'_> {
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
        let mut content = column![with_tail(bubble.into(), metrics, true, fill)]
            .spacing(4)
            .align_x(End);
        let mut tools = row![].spacing(8);
        if self.can_retry_pending(pending) {
            tools = tools.push(link("重试", Action::Retry(pending.id)));
        }
        if pending.removable() {
            content = content.push(tools.push(link("移除", Action::Remove(pending.id))));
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
