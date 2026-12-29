use super::*;
use chat_client::Draft;
use chat_ui_media::emoji::{CATEGORIES, Recent};

pub(super) fn send(c: &mut Chat, payload: Value) {
    if !writable(c, number(&payload["conversation"])) {
        return c.tool_error("当前会话无法发言");
    }
    if c.submit(Command::Send(payload, None)) {
        c.tool_done("已加入发件箱");
    } else {
        c.tool_error(c.state.notice.clone());
    }
}

impl Chat {
    pub(crate) fn review_draft(&mut self, draft: Draft) {
        let room = draft.conversation;
        let mut page = Page::new("确认发送草稿");
        page.note("发送至", &self.state.title);
        if draft.reply_to > 0 {
            let quoted = self
                .state
                .messages
                .iter()
                .find(|m| m.id == draft.reply_to)
                .map(|m| preview_prefix(m.summary(), 120).to_owned())
                .unwrap_or_else(|| format!("消息 #{}", draft.reply_to));
            page.note("回复", quoted);
        }
        page.note(
            if draft.markdown {
                "正文 · Markdown"
            } else {
                "正文"
            },
            &draft.text,
        );
        let label = if draft.mention_all {
            "确认发送并提醒所有人"
        } else {
            "确认发送"
        };
        for (label, send) in [(label, true), ("移除发送选项并返回编辑", false)] {
            let expected = draft.clone();
            page.button(label, "", move |c, _| {
                if c.state.active != room || c.drafts.get(room) != Some(&expected) {
                    return c.tool_error("草稿已更改，请返回查看最新内容");
                }
                if !c.state.writable {
                    return c.tool_error("当前会话无法发言");
                }
                if !send {
                    c.drafts.edit(room, |d| {
                        d.reply_to = 0;
                        d.markdown = false;
                        d.mention_all = false;
                    });
                    c.state.markdown = false;
                } else {
                    if expected.mention_all
                        && !c.state.rooms.iter().any(|r| r.id == room && r.manager)
                    {
                        return c.tool_error("仅群主和管理员可提醒所有人");
                    }
                    if !c.queue_draft(expected.clone()) {
                        return c.tool_error(c.state.notice.clone());
                    }
                }
                c.close_tools();
            });
        }
        self.show_tool(page);
    }
}

pub(super) fn editor(c: &mut Chat, room: i64, reply: Option<(i64, &str)>) {
    let Some(r) = c.state.rooms.iter().find(|r| r.id == room) else {
        return c.tool_error("请先选择会话");
    };
    if !writable(c, room) {
        return c.tool_error("当前会话无法发言");
    }
    let group = r.readers == Readers::Group;
    let mut p = Page::new(if reply.is_some() {
        "回复消息"
    } else {
        "撰写消息"
    });
    p.note("发送至", &r.title);
    if let Some((_, snippet)) = reply {
        p.note("回复", snippet);
    }
    let body = p.text("消息内容", "");
    for (label, markdown, mention_all) in [
        ("发送", false, false),
        ("发送 Markdown", true, false),
        ("@所有人并发送", false, true),
        ("@所有人并发送 Markdown", true, true),
    ] {
        if mention_all && !(group && r.manager) {
            continue;
        }
        let reply_to = reply.map_or(0, |(id, _)| id);
        p.button(label, "", move |c, f| {
            if f[body].trim().is_empty() || f[body].contains('\0') {
                return c.tool_error("请填写有效的消息内容");
            }
            if mention_all && !c.state.rooms.iter().any(|r| r.id == room && r.manager) {
                return c.tool_error("仅群主和管理员可提醒所有人");
            }
            let draft = Draft {
                conversation: room,
                text: f[body].clone(),
                markdown,
                mention_all,
                reply_to,
                ..Draft::default()
            };
            send(c, draft.message());
        });
    }
    // 重连恢复后页面位置会变，点击时再取。
    let input = move |c: &Chat| Composer::Form {
        page: c.tools.history.len() - 1,
        field: body,
    };
    p.button("插入表情", "", move |c, _| input(c).emoji(c));
    if group {
        p.button(
            "@群成员",
            "也可以在正文中输入 @账号",
            move |c, _| {
                input(c).mention(c, room);
            },
        );
    }
    if reply.is_none() && (group || r.owner) {
        p.button("发起投票", "单选、多选或测验", move |c, _| {
            poll::create(c, room)
        });
    }
    c.show_tool(p);
}

/// 从表情或成员选择器返回原输入页，保留回复对象和现有正文。
#[derive(Clone, Copy)]
pub(super) enum Composer {
    Form {
        page: usize,
        field: usize,
    },
    Inline {
        room: i64,
        edited: i64,
        start: usize,
        end: usize,
    },
}

impl Composer {
    pub(super) fn inline(c: &Chat, selection: Option<(usize, usize)>) -> Self {
        let room = c.state.active;
        let text = &c.state.draft;
        let byte = |offset: usize| {
            let mut remaining = offset;
            for (i, ch) in text.char_indices() {
                if remaining < ch.len_utf16() {
                    return i;
                }
                remaining -= ch.len_utf16();
            }
            text.len()
        };
        let (a, b) = selection.map_or((text.len(), text.len()), |(a, b)| (byte(a), byte(b)));
        Self::Inline {
            room,
            edited: c.drafts.get(room).map_or(0, |d| d.edited),
            start: a.min(b),
            end: a.max(b),
        }
    }

    pub(super) fn mention(self, c: &mut Chat, room: i64) {
        c.tool_request("get_members", json!({"conversation":room}), move |c, r| {
            let mut picker = Page::new("提醒群成员");
            if matches!(self, Self::Inline { .. })
                && c.state.rooms.iter().any(|r| r.id == room && r.manager)
            {
                let on = c.drafts.get(room).is_some_and(|d| d.mention_all);
                picker.button(
                    if on {
                        "取消提醒所有人"
                    } else {
                        "@所有人"
                    },
                    "发送前需确认",
                    move |c, _| {
                        if c.state.active != room
                            || !c.state.writable
                            || !c.state.rooms.iter().any(|r| r.id == room && r.manager)
                        {
                            return c.tool_error("当前不能提醒所有人");
                        }
                        c.drafts.edit(room, |d| d.mention_all = !on);
                        c.close_tools();
                    },
                );
            }
            for v in list(&r["members"]) {
                if v["id"] == c.state.user {
                    continue;
                }
                let mention = format!("@{} ", text(&v["username"]));
                picker.button(author(v), mention.trim().to_owned(), move |c, _| {
                    self.append(c, &mention)
                });
            }
            if matches!(self, Self::Inline { .. }) {
                c.replace_tool(picker);
            } else {
                c.show_tool(picker);
            }
        });
    }
    fn append(self, c: &mut Chat, value: &str) {
        let (page_index, field) = match self {
            Composer::Inline {
                room,
                edited,
                start,
                end,
            } => {
                if room != c.state.active || !c.state.writable {
                    return c.tool_error("当前无法发言");
                }
                let mut text = c.state.draft.clone();
                if c.drafts.get(room).map_or(0, |d| d.edited) != edited
                    || text.get(start..end).is_none()
                {
                    return c.tool_error("草稿已变化，请重新选择插入位置");
                }
                let pad = value.starts_with('@')
                    && start > 0
                    && !text[..start].ends_with(char::is_whitespace);
                text.replace_range(start..end, value);
                if pad {
                    text.insert(start, ' ');
                }
                c.edit(room, text);
                return c.close_tools();
            }
            Composer::Form { page, field } => (page, field),
        };
        let Some(page) = c.tools.history.get_mut(page_index) else {
            return c.tool_error("输入页已关闭");
        };
        let body = &mut page.inputs[field];
        if value.starts_with('@') && !body.is_empty() && !body.ends_with(char::is_whitespace) {
            body.push(' ');
        }
        body.push_str(value);
        page.edited = true;
        page.view.rows[field].detail.clone_from(body);
        c.tools.history.truncate(page_index + 1);
        c.present_tool();
    }

    pub(super) fn emoji(self, c: &mut Chat) {
        let mut picker = Page::new("插入表情");
        let recent = Recent::load();
        if !recent.items().is_empty() {
            let items = recent.items().to_vec();
            picker.button("最近使用", items.join(" "), move |c, _| {
                self.category(c, "最近使用", &items)
            });
        }
        for &(icon, name, items) in CATEGORIES {
            picker.button(format!("{icon}　{name}"), "", move |c, _| {
                self.category(c, name, items)
            });
        }
        c.show_tool(picker);
    }

    fn category(self, c: &mut Chat, name: &str, items: &[&'static str]) {
        let mut p = Page::new(name);
        for &value in items {
            p.button(value, "", move |c, _| {
                self.append(c, value);
                let mut recent = Recent::load();
                recent.remember(value);
                if recent.save().is_err() {
                    c.tool_error("表情已插入，无法保存最近使用记录");
                }
            });
        }
        c.show_tool(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_picker_handles_surrogate_pairs_and_rejects_an_obsolete_selection() {
        let mut c = Chat::default();
        c.state.active = 4;
        c.state.writable = true;
        c.edit(4, "甲😀乙".into());
        let Action::Insert { start, end, .. } = Action::Emoji.at_bytes(&c.state.draft, 7, 3) else {
            panic!()
        };
        assert_eq!((start, end), (3, 1));
        let picker = Composer::inline(&c, Some((start, end)));
        picker.append(&mut c, "🌳");
        assert_eq!(c.state.draft, "甲🌳乙");
        picker.append(&mut c, "过期插入");
        assert_eq!(c.state.draft, "甲🌳乙");
        let Action::Insert { start, end, .. } = Action::Mention.at_chars(&c.state.draft, 2, 2)
        else {
            panic!()
        };
        Composer::inline(&c, Some((start, end))).append(&mut c, "@bob ");
        assert_eq!(c.state.draft, "甲🌳 @bob 乙");
    }
    #[test]
    fn inserting_values_returns_to_the_same_reply_without_losing_its_body() {
        let mut c = Chat::at(String::new());
        let mut p = Page::new("回复消息");
        p.note("回复", "原文");
        let field = p.field("消息内容", "同意");
        c.show_tool(p);
        let target = Composer::Form { page: 0, field };
        c.show_tool(Page::new("选择表情"));
        c.show_tool(Page::new("手势"));
        target.append(&mut c, "👍");
        c.show_tool(Page::new("提醒群成员"));
        target.append(&mut c, "@bob ");
        assert_eq!(c.tools.history.len(), 1);
        assert_eq!(c.state.tools.rows[0].detail, "原文");
        assert_eq!(c.state.tools.rows[field].detail, "同意👍 @bob ");
        assert_eq!(c.tools.history[0].inputs[field], "同意👍 @bob ");
    }
}
