use super::*;

impl Chat {
    pub(super) fn queue(&mut self) {
        self.show_tool(self.queue_page());
    }

    pub(crate) fn refresh_queue(&mut self, outbox_changed: bool) {
        let Some(index) = self
            .tools
            .history
            .iter()
            .position(|p| matches!(p.kind, PageKind::Queue))
        else {
            return;
        };
        let page = self.queue_page();
        if outbox_changed || self.tools.history[index].view.rows != page.view.rows {
            self.tools.history[index] = page;
            if index + 1 == self.tools.history.len() {
                self.present_tool();
            }
        }
    }

    fn queue_page(&self) -> Page {
        let mut p = Page::new("草稿与发件箱");
        p.kind = PageKind::Queue;
        for room in self.state.rooms.iter().filter(|r| !r.hidden) {
            let id = room.id;
            let text = self.drafts.text(id);
            if text.is_empty() {
                continue;
            }
            let title = room.title.clone();
            let body = text.to_owned();
            p.button(format!("草稿 · {title}"), text, move |c, _| {
                let mut draft = Page::new("草稿");
                draft.note(&title, &body);
                draft.button("打开会话", "", move |c, _| c.tool_open(id));
                let copy = body.clone();
                draft.button("复制草稿", "", move |c, _| c.copy_text(&copy));
                let expected = body.clone();
                draft.danger("删除草稿", "", move |c, _| {
                    let expected = expected.clone();
                    c.confirm(
                        "删除草稿？",
                        "其他设备上的草稿也会删除。",
                        move |c| {
                            if c.drafts.text(id) != expected {
                                return c.tool_error("草稿已更新，请重新打开");
                            }
                            c.drafts.edit(id, |d| *d = Default::default());
                            if id == c.state.active {
                                c.state.draft.clear();
                            }
                            c.save_drafts(true);
                            c.tool_done("草稿已删除");
                        },
                    );
                });
                c.show_tool(draft);
            });
        }
        for item in &self.outbox {
            let id = item.id;
            let mut text = item.preview();
            if let Some(at) = item
                .created
                .and_then(chrono::DateTime::from_timestamp_millis)
            {
                text = format!(
                    "{} · {text}",
                    at.with_timezone(&chrono::Local).format("%m/%d %H:%M")
                );
            }
            if let Some(reason) = item.failure()
                && self.state.online
                && item.params["conversation"]
                    .as_i64()
                    .is_some_and(|room| writable(self, room))
            {
                p.button(format!("重试 · {text}"), reason, move |c, _| {
                    let Some(room) = c
                        .outbox
                        .iter()
                        .find(|job| job.id == id && job.failure().is_some())
                        .and_then(|job| job.params["conversation"].as_i64())
                    else {
                        return c.tool_error("待发送消息已更新，请重新打开发件箱");
                    };
                    if !writable(c, room) {
                        return c.tool_error("目标会话当前无法发言");
                    }
                    c.queue_change(Command::Retry(id), "正在重试")
                });
            } else {
                p.note(item.status(), &text);
            }
            if item.removable() {
                let label = if item.failure().is_some() {
                    "移除失败消息"
                } else {
                    "移除待发送消息"
                };
                p.danger(label, text, move |c, _| {
                    c.confirm(
                        "移除消息？",
                        "此消息将从本机发件箱移除。",
                        move |c| {
                            if !c.outbox.iter().any(|job| job.id == id && job.removable()) {
                                return c.tool_error("待发送消息已更新，请重新打开发件箱");
                            }
                            c.queue_change(Command::Remove(id), "已移除")
                        },
                    )
                });
            }
        }
        for job in &self.uploads {
            let id = job.id;
            let name = job.filename.clone();
            let current = job.clone();
            p.button(
                format!("继续上传 · {name}"),
                format!("已上传 {} / {} 字节", job.confirmed, job.size),
                move |c, _| c.resume_upload(current.clone()),
            );
            let consequence = if job.recording().is_some() {
                "录音只保存在本机，移除后无法恢复。"
            } else {
                "原文件将保留。"
            };
            p.danger("移除上传任务", name, move |c, _| {
                c.confirm("移除上传任务？", consequence, move |c| {
                    c.tool_mutate("cancel_attachment", json!({"upload":id}), "已移除任务")
                })
            });
        }
        if p.view.rows.is_empty() {
            p.note("暂无草稿或待发送消息", "");
        }
        p
    }

    fn queue_change(&mut self, cmd: Command, message: &str) {
        if self.submit(cmd) {
            self.tool_done(message)
        } else {
            self.tool_error(self.state.notice.clone())
        }
    }
}
