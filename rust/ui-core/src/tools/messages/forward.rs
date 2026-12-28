use super::*;

pub(super) fn selection(p: &mut Page, rows: &[Value], user: i64, room: i64) {
    let texts: Arc<[_]> = rows
        .iter()
        .rev()
        .map(|v| (v["deleted"] != true).then(|| text(&v["text"]).to_owned()))
        .collect();
    let summaries: Vec<_> = rows
        .iter()
        .rev()
        .enumerate()
        .map(|(i, v)| format!("{}. {}　{}", i + 1, author(v), preview(v)))
        .collect();
    let choices: Vec<_> = rows
        .iter()
        .rev()
        .map(|v| {
            (
                number(&v["id"]),
                v["deleted"] != true && v["content"] == "message",
                v["deleted"] != true && v["from"] == user,
            )
        })
        .collect();
    p.button("多选消息", "复制、转发或撤回", move |c, _| {
        let mut p = Page::new("多选消息");
        let positions = p.field("本页消息序号，用逗号或空格分隔", "");
        let texts = texts.clone();
        p.button(
            "复制所选消息",
            "按发送顺序复制",
            move |c, f| {
                let Some(indices) = selected(&f[positions], texts.len()) else {
                    return c.tool_error("请填写本页有效的消息序号");
                };
                let Some(lines) = indices
                    .into_iter()
                    .rev()
                    .map(|i| texts[i].as_deref())
                    .collect::<Option<Vec<_>>>()
                else {
                    return c.tool_error("无法复制已撤回的消息");
                };
                c.copy_text(&lines.join("\n"));
            },
        );
        for (label, bundle) in [("逐条转发", false), ("合并转发", true)] {
            let choices = choices.clone();
            p.button(label, "", move |c, f| {
                let Some(indices) = selected(&f[positions], choices.len()) else {
                    return c.tool_error("请填写本页有效的消息序号");
                };
                if bundle && indices.len() < 2 {
                    return c.tool_error("合并转发至少选择两条消息");
                }
                if indices.iter().any(|&i| !choices[i].1) {
                    return c.tool_error("只能转发未撤回的普通消息或附件");
                }
                let ids = indices.iter().rev().map(|&i| choices[i].0).collect();
                targets(c, ids, bundle);
            });
        }
        let choices = choices.clone();
        p.danger(
            "撤回所选消息",
            "仅可撤回自己发送的消息",
            move |c, f| {
                let Some(indices) = selected(&f[positions], choices.len()) else {
                    return c.tool_error("请填写本页有效的消息序号");
                };
                if indices.iter().any(|&i| !choices[i].2) {
                    return c.tool_error("只能撤回自己发送且尚未撤回的消息");
                }
                let ids: Vec<_> = indices.into_iter().map(|i| choices[i].0).collect();
                c.confirm(
                    "撤回所选消息？",
                    format!("共 {} 条，所有成员都将看到撤回提示。", ids.len()),
                    move |c| retract(c, room, ids.clone()),
                );
            },
        );
        p.note("本页消息", summaries.join("\n"));
        c.show_tool(p);
    });
}

pub(super) fn retract(c: &mut Chat, room: i64, mut ids: Vec<i64>) {
    if let Some(id) = ids.pop() {
        c.tool_request(
            "delete_message",
            json!({"conversation":room,"message":id}),
            move |c, updated| {
                c.event(Event::Notification("message_updated".into(), updated));
                retract(c, room, ids);
            },
        );
    } else {
        c.tool_done("已撤回所选消息");
    }
}

pub(super) fn targets(c: &mut Chat, ids: Vec<i64>, bundle: bool) {
    let mut p = Page::new("选择转发会话");
    let mut found = false;
    for r in c
        .state
        .rooms
        .iter()
        .filter(|r| !r.hidden && r.posting.writable())
    {
        let room = r.id;
        let ids = ids.clone();
        found = true;
        p.button(
            &r.title,
            format!("转发 {} 条消息", ids.len()),
            move |c, _| {
                if !writable(c, room) {
                    return c.tool_error("此会话无法发言");
                }
                if bundle {
                    return compose::send(c, json!({"conversation":room,"bundle":ids}));
                }
                for (n, id) in ids.iter().enumerate() {
                    if !c.submit(Command::Send(
                        json!({"conversation":room,"forward":id}),
                        None,
                    )) {
                        return c.tool_error(format!(
                            "已加入发件箱 {n} 条，其余未发送。{}",
                            c.state.notice
                        ));
                    }
                }
                c.tool_done("已加入发件箱");
            },
        );
    }
    if !found {
        p.note("暂无可转发的会话", "");
    }
    c.show_tool(p);
}

impl Target {
    pub(super) fn bundle(self, c: &mut Chat, after: i64) {
        let mut params = self.params();
        params["after"] = after.into();
        c.tool_request("get_forwarded_messages", params, move |c, r| {
            let mut p = Page::new("合并转发的聊天记录");
            for v in list(&r["items"]) {
                let label = format!("{} · {}", text(&v["author"]), date(&v["created"]));
                if text(&v["filename"]).is_empty() {
                    p.note(label, text(&v["body"]));
                } else {
                    let mut item = v.clone();
                    item["conversation"] = self.room.into();
                    item["id"] = self.id.into();
                    item["attachment"] = v.clone();
                    p.button(
                        label,
                        format!("下载 {}　{}", text(&v["filename"]), text(&v["caption"])),
                        move |c, _| c.attachment(&item),
                    );
                }
            }
            let next = number(&r["next"]);
            if next > after {
                p.button("下一页", "", move |c, _| self.bundle(c, next));
            }
            show_page(c, p, after != 0);
        });
    }
}
