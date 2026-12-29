use super::*;
use chat_client::{MessageRevision, preview_prefix};
use chat_ui_media::rich_text::{RichText, open_link};

mod compose;
mod forward;
mod poll;
mod search;

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn author(v: &Value) -> &str {
    ["remark", "nickname", "username"]
        .into_iter()
        .map(|k| text(&v[k]))
        .find(|v| !v.is_empty())
        .unwrap_or("用户")
}

fn date(v: &Value) -> String {
    chrono::DateTime::from_timestamp_millis(number(v))
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn preview(v: &Value) -> String {
    let s = chat_client::conversation_preview(v);
    preview_prefix(&s, 120).to_owned()
}

fn show_page(c: &mut Chat, p: Page, replace: bool) {
    if replace {
        c.replace_tool(p);
    } else {
        c.show_tool(p);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    room: i64,
    id: i64,
}

#[derive(Clone)]
pub(super) struct MessagePage {
    target: Target,
    activity: Activity,
    content: Content,
}

#[derive(Clone)]
enum Content {
    Details {
        row: Arc<Value>,
        positions: Arc<Value>,
        saved: bool,
    },
    Reactions,
    Ballot {
        question: Arc<str>,
        can_close: bool,
        selected: i64,
    },
}

impl MessagePage {
    fn render(self, c: &Chat) -> Page {
        let mut page = match &self.content {
            Content::Details {
                row,
                positions,
                saved,
            } => self
                .target
                .details(c, row, positions.clone(), *saved, &self.activity),
            Content::Reactions => self.target.react(&self.activity),
            Content::Ballot {
                question,
                can_close,
                selected,
            } => self
                .target
                .ballot(question, *can_close, *selected, &self.activity),
        };
        page.kind = PageKind::Message(Box::new(self));
        page
    }

    fn refreshed(&self, update: &Activity) -> Option<Self> {
        let mut next = self.clone();
        if !next.activity.merge(update) {
            return None;
        }
        match &mut next.content {
            Content::Details { .. } => {}
            Content::Reactions if next.activity.reactions == self.activity.reactions => {
                return None;
            }
            Content::Reactions => {}
            Content::Ballot { selected, .. } => {
                let summary = next.activity.poll.as_ref()?;
                let previous = self.activity.poll.as_ref()?;
                if summary == previous {
                    return None;
                }
                if summary["closed"] == true || summary["selection"] != previous["selection"] {
                    *selected = number(&summary["selection"]);
                }
            }
        }
        Some(next)
    }
}

impl Chat {
    pub(crate) fn refresh_message_tools(&mut self, room: i64, id: i64, update: &Activity) {
        let target = Target { room, id };
        for i in 0..self.tools.history.len() {
            let PageKind::Message(watch) = &self.tools.history[i].kind else {
                continue;
            };
            if watch.target != target {
                continue;
            }
            let Some(next) = watch.refreshed(update) else {
                continue;
            };
            if i + 2 == self.tools.history.len()
                && let PageKind::Voters(choice) = self.tools.history[i + 1].kind
                && matches!(watch.content, Content::Ballot { .. })
                && let (Some(old), Some(summary)) = (&watch.activity.poll, &next.activity.poll)
            {
                let visible = summary["anonymous"] != true
                    && (summary["closed"] == true || number(&summary["selection"]) != 0);
                let changed = poll::voters_changed(old, summary, choice);
                self.tools.history[i] = next.render(self);
                if !visible {
                    self.tools.history.pop();
                    self.present_tool();
                } else if changed {
                    target.voters(self, choice, 0);
                }
                return;
            }
            let page = next.render(self);
            if i + 1 == self.tools.history.len() {
                self.state.tools.rows.clone_from(&page.view.rows);
                self.state.tools.generation = self.state.tools.generation.wrapping_add(1);
            }
            self.tools.history[i] = page;
        }
    }
}

impl Chat {
    pub(crate) fn review_link(&mut self, url: String) {
        let mut p = Page::new("在默认浏览器打开此链接？");
        p.note("目标地址", &url);
        let address = url.clone();
        p.button("复制地址", "", move |c, _| c.copy_text(&address));
        p.button("打开链接", "", move |c, _| {
            let address = url.clone();
            c.media_task(
                false,
                move |_| async move {
                    if open_link(&address) {
                        Ok(())
                    } else {
                        Err("无法打开浏览器，可复制地址手动访问".into())
                    }
                },
                |c, ()| c.close_tools(),
            );
        });
        self.show_tool(p);
    }
}

fn text_actions(p: &mut Page, label: String, v: &Value) {
    let raw = text(&v["text"]);
    let rich = RichText::parse(raw, v["markdown"] == true);
    let rendered = rich.text();
    p.note(label, &rendered);
    let body = raw.to_owned();
    p.button("复制消息", "", move |c, _| c.copy_text(&body));
    if rendered != raw {
        p.button("复制渲染文本", "", move |c, _| c.copy_text(&rendered));
    }
    for (i, code) in rich.blocks.into_iter().enumerate() {
        p.button(format!("复制代码块 {}", i + 1), "", move |c, _| {
            c.copy_text(&code)
        });
    }
    for (i, url) in rich.links.into_iter().enumerate() {
        p.button(
            format!("查看链接 {}", i + 1),
            url.clone(),
            move |c, _| c.review_link(url.clone()),
        );
    }
}

impl Target {
    fn activity(self, c: &Chat, v: &Value) -> Activity {
        let mut latest = Activity::parse(v, c.state.user);
        if self.room == c.state.active
            && let Ok(i) = c.state.messages.binary_search_by_key(&self.id, |m| m.id)
        {
            latest.merge(&c.state.messages[i].interactions);
        }
        for p in &c.tools.history {
            if let PageKind::Message(watch) = &p.kind
                && watch.target == self
            {
                latest.merge(&watch.activity);
            }
        }
        latest
    }

    fn locate(self, c: &mut Chat) {
        if c.locate(self.room, self.id) {
            c.close_tools();
        } else {
            c.tool_error("无法定位原消息");
        }
    }

    fn params(self) -> Value {
        json!({"conversation":self.room,"message":self.id})
    }

    fn load(
        self,
        c: &mut Chat,
        loaded: impl FnOnce(&mut Chat, &Value, &Value) + Send + Sync + 'static,
    ) {
        let Self { room, id } = self;
        c.tool_request(
            "get_messages",
            json!({"conversation":room,"around":id}),
            move |c, page| {
                let Some(v) = list(&page["messages"])
                    .iter()
                    .find(|v| v["id"] == id && v["conversation"] == room && v["deleted"] != true)
                else {
                    return c.tool_error("原消息已不可用");
                };
                loaded(c, v, &page["read_positions"]);
            },
        );
    }

    fn open(self, c: &mut Chat) {
        self.load(c, move |c, v, positions| {
            let v = v.clone();
            let positions = positions.clone();
            c.tool_request(
                "get_message_bookmark",
                json!({"message":self.id}),
                move |c, r| {
                    let page = MessagePage {
                        target: self,
                        activity: self.activity(c, &v),
                        content: Content::Details {
                            row: Arc::new(v),
                            positions: Arc::new(positions),
                            saved: r["bookmarked"] == true,
                        },
                    };
                    c.show_tool(page.render(c));
                },
            );
        });
    }

    fn details(
        self,
        c: &Chat,
        v: &Value,
        positions: Arc<Value>,
        saved: bool,
        activity: &Activity,
    ) -> Page {
        let Self { room, id } = self;
        let mut p = Page::new("消息详情");
        if c.state.active == room && c.state.messages.iter().any(|m| m.id == id) {
            p.button(
                "选择消息",
                "Ctrl 单击多选，Shift 单击选择范围",
                move |c, _| {
                    c.close_tools();
                    c.select_message(id, false);
                },
            );
        }
        let current = c.state.rooms.iter().find(|r| r.id == room);
        let mine = v["from"] == c.state.user;
        let ordinary = v["content"] == "message";
        let can_post = writable(c, room);
        let sender = author(v);
        let timestamp = date(&v["timestamp"]);
        let edited = if v["edited_at"].is_number() {
            " · 已编辑"
        } else {
            ""
        };
        text_actions(&mut p, format!("{sender} · {timestamp}{edited}"), v);
        p.button("定位原消息", "", move |c, _| self.locate(c));
        if let Some(caption) = v["caption"].as_str().filter(|s| !s.is_empty()) {
            let caption = caption.to_owned();
            p.button("复制附件说明", "", move |c, _| c.copy_text(&caption));
        }
        if let Some(source) = v["forwarded_from"].as_str().filter(|s| !s.is_empty()) {
            p.note("转发自", source);
        }
        if let Some(reply) = v["reply"]["id"].as_i64() {
            let quote = &v["reply"];
            if quote["deleted"] == true {
                p.note("原消息已撤回", "");
            } else {
                let target = Target { room, id: reply };
                p.button(
                    format!("查看被回复的消息 · {}", author(quote)),
                    text(&quote["text"]),
                    move |c, _| target.open(c),
                );
            }
        }
        if v["attachment"].is_object() {
            let attachment = v.clone();
            p.button("下载附件", text(&v["caption"]), move |c, _| {
                c.attachment(&attachment)
            });
        }
        if v["content"] == "poll" {
            p.button("投票与结果", activity.poll_status(), move |c, _| {
                self.poll(c)
            });
        } else if v["content"] == "bundle" {
            p.button("查看聊天记录", "", move |c, _| self.bundle(c, 0));
        }
        if can_post {
            if c.state.active == room {
                p.button("在输入栏回复", "保留当前草稿", move |c, _| {
                    c.close_tools();
                    c.dispatch(Action::ReplyTo { message: id });
                });
            }
            let quoted = preview(v);
            p.button("回复", "", move |c, _| {
                compose::editor(c, room, Some((id, &quoted)))
            });
            if c.state.active == room {
                p.button("用文件或语音回复", "", move |c, _| c.send_media(id));
            }
            if mine && Message::editable_content(v) {
                let old = text(&v["text"]).to_owned();
                let revision = MessageRevision::of(v);
                p.button("编辑消息", "", move |c, _| {
                    self.edit_text(c, &old, revision)
                });
            }
        }
        if ordinary {
            p.button("转发", "", move |c, _| {
                forward::targets(c, vec![id], false)
            });
        }
        let summary = activity
            .reactions
            .as_ref()
            .map_or("", |r| r.summary.as_str());
        if can_post {
            p.button("表情回应", summary, move |c, _| {
                let page = MessagePage {
                    target: self,
                    activity: self.activity(c, &Value::Null),
                    content: Content::Reactions,
                };
                c.show_tool(page.render(c))
            });
        } else if !summary.is_empty() {
            p.note("表情回应", summary);
        }
        bookmark_button(&mut p, id, saved);
        if let Some(r) = current {
            if r.manager && r.readers == Readers::Group {
                if r.pinned_message.as_ref().is_some_and(|pin| pin.id == id) {
                    p.button("取消置顶消息", "", move |c, _| {
                        c.tool_mutate(
                            "unpin_group_message",
                            json!({"conversation":room}),
                            "已取消置顶",
                        )
                    });
                } else {
                    p.button("置顶消息", "所有群成员可见", move |c, _| {
                        c.tool_mutate("pin_group_message", self.params(), "消息已置顶")
                    });
                }
            }
            if mine && r.readers != Readers::None {
                p.button("已读详情", "", move |c, _| {
                    self.readers(c, (*positions).clone())
                });
            }
        }
        p.button(
            "打开会话",
            current.map_or("", |r| r.title.as_str()),
            move |c, _| c.tool_open(room),
        );
        if mine {
            p.danger("撤回消息", "", move |c, _| {
                c.confirm(
                    "撤回消息？",
                    "所有成员都将看到撤回提示。",
                    move |c| self.update(c, None),
                )
            });
        }
        p
    }

    fn update(self, c: &mut Chat, body: Option<&str>) {
        let mut params = self.params();
        let (method, notice) = if let Some(body) = body {
            params["text"] = body.into();
            ("edit_message", "消息已编辑")
        } else {
            ("delete_message", "消息已撤回")
        };
        c.tool_request(method, params, move |c, updated| {
            // 服务端不会向发起请求的窗口重复推送消息变更。
            c.event(Event::Notification("message_updated".into(), updated));
            c.close_tools();
            c.state.notice = notice.into();
        });
    }

    fn edit_text(self, c: &mut Chat, old: &str, revision: MessageRevision) {
        let mut p = Page::new("编辑消息");
        let body = p.text("消息内容", old);
        let original = old.to_owned();
        p.button("保存", "", move |c, f| {
            if f[body] == original {
                return c.close_tools();
            }
            if f[body].trim().is_empty() || f[body].contains('\0') {
                return c.tool_error("请填写有效的消息内容");
            }
            self.save_edit(c, original.clone(), revision, f[body].clone(), false);
        });
        c.show_tool(p);
    }

    fn save_edit(
        self,
        c: &mut Chat,
        expected: String,
        revision: MessageRevision,
        body: String,
        confirming: bool,
    ) {
        self.load(c, move |c, current, _| {
            if !writable(c, self.room) {
                return c.tool_error("当前会话无法发言");
            }
            if current["from"] != c.state.user || !Message::editable_content(current) {
                return c.tool_error("此消息已无法编辑");
            }
            let latest = MessageRevision::of(current);
            let text = text(&current["text"]);
            if text == body {
                return c.close_tools();
            }
            if latest == revision && text == expected {
                return self.update(c, Some(&body));
            }
            let text = text.to_owned();
            let mut p = Page::new("确认覆盖消息");
            p.note("其他设备已修改这条消息，继续保存将覆盖以下内容", &text);
            p.danger("继续保存", "", move |c, _| {
                self.save_edit(c, text.clone(), latest, body.clone(), true);
            });
            show_page(c, p, confirming);
        });
    }

    fn react(self, activity: &Activity) -> Page {
        let mine = activity.reactions.as_ref().map_or("", |r| r.mine.as_str());
        let mut p = Page::new("表情回应");
        for (emoji, label) in [
            ("👍", "赞"),
            ("❤️", "喜欢"),
            ("😂", "大笑"),
            ("😮", "惊讶"),
            ("😢", "难过"),
            ("🎉", "庆祝"),
        ] {
            let selected = emoji == mine;
            p.button(
                format!("{emoji}  {label}"),
                if selected {
                    "再次点击取消回应"
                } else {
                    ""
                },
                move |c, _| {
                    if !writable(c, self.room) {
                        return c.tool_error("当前会话无法发言");
                    }
                    let mut params = self.params();
                    params["emoji"] = if selected { "" } else { emoji }.into();
                    c.tool_request("set_message_reaction", params, move |c, r| {
                        c.update_activity(self.room, self.id, &r);
                        c.tool_done(if selected {
                            "已取消回应"
                        } else {
                            "已回应"
                        });
                    });
                },
            );
        }
        p
    }

    fn readers(self, c: &mut Chat, positions: Value) {
        c.tool_request(
            "get_members",
            json!({"conversation":self.room}),
            move |c, r| {
                let mut read = Vec::new();
                let mut unread = Vec::new();
                for member in list(&r["members"]) {
                    let uid = number(&member["id"]);
                    if uid <= 0
                        || uid == c.state.user
                        || number(&member["joined_message_id"]) >= self.id
                    {
                        continue;
                    }
                    let reached = list(&positions)
                        .iter()
                        .any(|v| v["user"] == uid && number(&v["message"]) >= self.id);
                    let names = if reached { &mut read } else { &mut unread };
                    names.push(author(member));
                }
                let mut p = Page::new("已读详情");
                p.note(format!("已读 {} 人", read.len()), read.join("、"));
                p.note(format!("未读 {} 人", unread.len()), unread.join("、"));
                c.show_tool(p);
            },
        );
    }
}

fn bookmark_button(p: &mut Page, id: i64, saved: bool) {
    let (label, done) = if saved {
        ("取消收藏", "已取消收藏")
    } else {
        ("收藏消息", "已收藏")
    };
    p.button(label, "", move |c, _| {
        c.tool_mutate(
            "set_message_bookmark",
            json!({"message":id,"bookmarked":!saved}),
            done,
        )
    });
}

impl Chat {
    pub(super) fn messages(&mut self) {
        if self.state.active <= 0 {
            return self.tool_error("请先选择会话");
        }
        self.history_page(self.state.active, None);
    }

    fn history_page(&mut self, room: i64, before: Option<i64>) {
        let mut params = json!({"conversation":room});
        if let Some(id) = before {
            params["before"] = id.into();
        }
        self.tool_request("get_messages", params, move |c, r| {
            let mut p = Page::new("聊天记录");
            if let Some(pin) = c
                .state
                .rooms
                .iter()
                .find(|r| r.id == room)
                .and_then(|r| r.pinned_message.as_ref())
            {
                let target = Target { room, id: pin.id };
                p.button("查看置顶消息", "", move |c, _| target.open(c));
            }
            let rows = list(&r["messages"]);
            if rows.is_empty() {
                p.note("暂无消息", "");
            } else {
                forward::selection(&mut p, rows, c.state.user, room);
            }
            for (index, v) in rows.iter().rev().enumerate() {
                let target = Target {
                    room,
                    id: number(&v["id"]),
                };
                let heading = format!("{}. {} · {}", index + 1, author(v), date(&v["timestamp"]));
                if v["deleted"] == true {
                    p.note(heading, "消息已撤回");
                } else {
                    p.button(heading, preview(v), move |c, _| target.open(c));
                }
            }
            if r["has_more"] == true
                && let Some(id) = rows
                    .first()
                    .and_then(|v| v["id"].as_i64())
                    .filter(|&id| id > 0 && before.is_none_or(|b| id < b))
            {
                p.button("更早的消息", "", move |c, _| {
                    c.history_page(room, Some(id))
                });
            }
            show_page(c, p, before.is_some());
        });
    }

    pub(super) fn compose(&mut self) {
        compose::editor(self, self.state.active, None);
    }

    pub(super) fn search(&mut self) {
        search::form(self, None);
    }

    pub(super) fn bookmarks(&mut self) {
        search::results(self, json!({}), true);
    }
}

/// 用户输入的是页面上从 1 开始的序号，返回已排序的、从 0 开始的位置。
fn selected(input: &str, count: usize) -> Option<Vec<usize>> {
    let mut indices = Vec::new();
    for token in input
        .split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | '、'))
        .filter(|t| !t.is_empty())
    {
        let n = token.parse::<usize>().ok()?.checked_sub(1)?;
        if n >= count || indices.contains(&n) {
            return None;
        }
        indices.push(n);
    }
    indices.sort_unstable();
    (!indices.is_empty()).then_some(indices)
}

impl Chat {
    pub(crate) fn quick_tool(&mut self, action: Action) -> bool {
        let room = self.state.active;
        self.stop_typing();
        self.save_drafts(true);
        let selection = match action {
            Action::Insert { start, end, .. } => Some((start, end)),
            _ => None,
        };
        let input = compose::Composer::inline(self, selection);
        match action {
            Action::Search => self.search(),
            _ if !self.state.writable || room == 0 => return false,
            Action::Emoji | Action::Insert { mention: false, .. } => input.emoji(self),
            Action::Mention | Action::Insert { mention: true, .. }
                if self
                    .state
                    .rooms
                    .iter()
                    .any(|r| r.id == room && r.readers == Readers::Group) =>
            {
                self.show_tool(Page::new("提醒群成员"));
                input.mention(self, room);
            }
            Action::Mention | Action::Insert { mention: true, .. } => {
                return self.error("仅群聊支持提及成员");
            }
            Action::Attach => self.send_media(self.drafts.get(room).map_or(0, |d| d.reply_to)),
            _ => return false,
        }
        true
    }

    pub(crate) fn edit_last(&mut self) -> bool {
        let room = self.state.active;
        if !self.state.writable
            || !self.state.draft.is_empty()
            || self
                .drafts
                .get(room)
                .is_some_and(|draft| draft.reply_to > 0)
        {
            return false;
        }
        let Some(last) = self
            .state
            .messages
            .iter()
            .rev()
            .find(|m| m.mine && m.revision != MessageRevision::Deleted)
            .filter(|m| m.editable)
        else {
            return false;
        };
        let target = Target { room, id: last.id };
        let body = last.source.as_ref().unwrap_or(&last.body).clone();
        let revision = last.revision;
        self.stop_typing();
        target.edit_text(self, &body, revision);
        true
    }

    pub(crate) fn message_menu(&mut self, message: i64) -> bool {
        if !self.state.messages.iter().any(|m| m.id == message) {
            return false;
        }
        let target = Target {
            room: self.state.active,
            id: message,
        };
        let mut page = Page::new("消息操作");
        page.button(
            "选择消息",
            "可继续选择其他消息",
            move |c, _| {
                c.close_tools();
                c.select_message(message, false);
            },
        );
        self.show_tool(page);
        target.open(self);
        true
    }

    pub(crate) fn select_message(&mut self, message: i64, extend: bool) -> bool {
        let rows = &self.state.messages;
        let selected = &mut self.state.selected;
        selected.retain(|id| {
            rows.iter()
                .any(|m| m.id == *id && m.revision != MessageRevision::Deleted)
        });
        if message == 0 {
            selected.clear();
            return true;
        }
        let Some(end) = rows
            .iter()
            .position(|m| m.id == message && m.revision != MessageRevision::Deleted)
        else {
            return false;
        };
        if extend
            && let Some(start) = selected
                .last()
                .and_then(|id| rows.iter().position(|m| m.id == *id))
        {
            let mut range = selected.clone();
            for m in &rows[start.min(end)..=start.max(end)] {
                if m.revision != MessageRevision::Deleted && !range.contains(&m.id) {
                    range.push(m.id);
                }
                if range.len() > 50 {
                    return self.error("一次最多选择 50 条消息");
                }
            }
            *selected = range;
        } else if let Some(index) = selected.iter().position(|id| *id == message) {
            selected.remove(index);
        } else if selected.len() < 50 {
            selected.push(message);
        } else {
            return self.error("一次最多选择 50 条消息");
        }
        true
    }

    pub(crate) fn selection_menu(&mut self) -> bool {
        let room = self.state.active;
        let rows: Vec<_> = self
            .state
            .messages
            .iter()
            .filter(|m| {
                self.state.selected.contains(&m.id) && m.revision != MessageRevision::Deleted
            })
            .collect();
        if rows.len() != self.state.selected.len() || rows.is_empty() {
            self.state.selected.clear();
            return self.error("所选消息已变化，请重新选择");
        }
        let ids: Vec<_> = rows.iter().map(|m| m.id).collect();
        let lines = rows
            .iter()
            .map(|m| m.source.as_deref().unwrap_or(m.summary()))
            .collect::<Vec<_>>()
            .join("\n");
        let mut p = Page::new(format!("已选 {} 条消息", ids.len()));
        p.button(
            "复制所选消息",
            "按发送顺序复制",
            move |c, _| c.copy_text(&lines),
        );
        if rows.iter().all(|m| m.forwardable) {
            for (label, bundle) in [("逐条转发", false), ("合并转发", true)] {
                if !bundle || ids.len() > 1 {
                    let messages = ids.clone();
                    p.button(label, "", move |c, _| {
                        forward::targets(c, messages.clone(), bundle)
                    });
                }
            }
        } else {
            p.note("无法转发", "所选内容包含投票或合并记录");
        }
        if rows.iter().all(|r| r.mine) {
            p.danger("撤回所选消息", "", move |c, _| {
                let ids = ids.clone();
                c.confirm(
                    "撤回所选消息？",
                    format!("共 {} 条", ids.len()),
                    move |c| forward::retract(c, room, ids.clone()),
                );
            });
        }
        p.button("取消多选", "", |c, _| {
            c.state.selected.clear();
            c.close_tools();
        });
        self.show_tool(p);
        true
    }
}
