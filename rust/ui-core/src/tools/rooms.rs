use super::*;
use chrono::{DateTime, Local, Utc};
use std::collections::HashMap;

impl Chat {
    pub(super) fn room_settings(&mut self) {
        let id = self.state.active;
        let Some(room) = self.state.rooms.iter().find(|r| r.id == id) else {
            return self.tool_error("请先选择会话");
        };
        let mut p = Page::new(format!("会话设置 · {}", room.title));
        let pin = !room.pinned;
        p.button(
            if pin { "置顶会话" } else { "取消置顶" },
            "",
            move |c, _| {
                c.tool_mutate(
                    "set_conversation_pinned",
                    json!({"conversation":id,"pinned":pin}),
                    "置顶设置已更新",
                );
            },
        );
        let mark = !room.marked_unread;
        p.button(
            if mark {
                "标记未读"
            } else {
                "清除未读标记"
            },
            "",
            move |c, _| {
                c.tool_mutate(
                    "set_unread_mark",
                    json!({"conversation":id,"marked":mark}),
                    "未读标记已更新",
                );
            },
        );
        p.button("标为已读", "", move |c, _| {
            c.tool_mutate(
                "mark_conversations_read",
                json!({"conversation":id}),
                "会话已标为已读",
            );
        });
        let group = room.readers == Readers::Group;
        p.button("消息通知", notification_label(room), move |c, _| {
            c.notification_levels(id, group)
        });
        let folder = self
            .folders
            .iter()
            .find(|(fid, _)| *fid == room.folder)
            .map_or("未分组", |(_, name)| name.as_str());
        p.button("会话分组", folder, |c, _| c.folders());
        p.button(
            "隐藏会话",
            "收到新消息后会重新显示",
            move |c, _| {
                c.confirm(
                    "隐藏会话？",
                    "将从会话列表中隐藏，聊天记录会保留。",
                    move |c| {
                        c.tool_mutate(
                            "hide_conversation",
                            json!({"conversation":id}),
                            "已隐藏会话",
                        );
                    },
                );
            },
        );
        if room.last_id > 0 || !self.state.messages.is_empty() {
            p.danger(
                "清空聊天记录",
                "仅清空自己账号的聊天记录",
                move |c, _| c.clear_room_history(id),
            );
        }
        self.show_tool(p);
    }

    fn notification_levels(&mut self, id: i64, group: bool) {
        let mut p = Page::new("消息通知");
        for (label, level, hours) in [
            ("全部通知", 0, 0),
            ("仅提及", 1, 0),
            ("免打扰 1 小时", 2, 1),
            ("免打扰 8 小时", 2, 8),
            ("永久免打扰", 2, 0),
        ] {
            if level == 1 && !group {
                continue;
            }
            p.button(label, "", move |c, _| {
                let until = if hours == 0 {
                    0
                } else {
                    Utc::now().timestamp_millis() + hours * 3_600_000_i64
                };
                c.tool_mutate(
                    "set_notification_level",
                    json!({"conversation":id,"level":level,"until":until}),
                    "消息通知已更新",
                );
            });
        }
        self.show_tool(p);
    }

    fn clear_room_history(&mut self, id: i64) {
        // 在确认前固定清空边界，保留用户阅读提示期间收到的新消息。
        self.tool_request("get_messages", json!({"conversation":id}), move |c, page| {
            let Some(through) = page["messages"].as_array()
                .and_then(|messages| messages.last())
                .and_then(|m| m["id"].as_i64()).filter(|&id| id > 0) else {
                return c.tool_error("没有可清空的消息");
            };
            c.confirm("清空聊天记录？", "清空会同步到你的所有设备，无法撤销。其他成员的记录和你的草稿会保留，待发送消息和上传任务会继续。", move |c| {
                c.tool_mutate("clear_history", json!({"conversation":id,"through":through}), "已清空聊天记录");
            });
        });
    }

    pub(super) fn folders(&mut self) {
        let mut p = Page::new("会话分组");
        p.button("新建会话分组", "", |c, _| c.folder_name_form(0, ""));
        p.button(
            "所有会话标为已读",
            "包括未分组的会话",
            |c, _| {
                c.confirm(
                    "所有会话标为已读？",
                    "会同时清除所有未读标记。",
                    |c| {
                        c.tool_mutate("mark_conversations_read", json!({}), "所有会话已标为已读");
                    },
                );
            },
        );
        let mut counts = HashMap::new();
        for room in self.state.rooms.iter().filter(|r| !r.hidden) {
            *counts.entry(room.folder).or_insert(0_usize) += 1;
        }
        let mut add = |id: i64, name: &str| {
            let count = counts.get(&id).copied().unwrap_or_default();
            p.button(name, format!("{count} 个会话"), move |c, _| {
                c.folder_details(id)
            });
        };
        for (id, name) in &self.folders {
            add(*id, name);
        }
        add(0, "未分组");
        self.show_tool(p);
    }

    fn folder_details(&mut self, folder: i64) {
        let mut p = if folder == 0 {
            Page::new("未分组")
        } else {
            let Some(index) = self.folders.iter().position(|(id, _)| *id == folder) else {
                return self.tool_error("该分组已不存在");
            };
            let name = self.folders[index].1.clone();
            let mut p = Page::new(name.clone());
            p.button("重命名分组", "", move |c, _| {
                c.folder_name_form(folder, &name)
            });
            if index > 0 {
                reorder_button(&mut p, folder, true);
            }
            if index + 1 < self.folders.len() {
                reorder_button(&mut p, folder, false);
            }
            p.danger("删除分组", "保留组内会话", move |c, _| {
                c.confirm(
                    "删除分组？",
                    "组内会话将移至「未分组」。",
                    move |c| {
                        c.tool_mutate(
                            "delete_conversation_folder",
                            json!({"folder":folder}),
                            "已删除会话分组",
                        );
                    },
                );
            });
            p
        };
        let active = self.state.active;
        if let Some(room) = self
            .state
            .rooms
            .iter()
            .find(|room| room.id == active && room.folder != folder)
        {
            let label = if folder == 0 {
                "将当前会话移出分组"
            } else {
                "将当前会话移入此分组"
            };
            p.button(label, room.title.clone(), move |c, _| {
                c.tool_mutate(
                    "move_conversation_to_folder",
                    json!({"conversation":active,"folder":folder}),
                    "会话分组已更新",
                );
            });
        }
        let mut rooms = self
            .state
            .rooms
            .iter()
            .filter(|r| r.folder == folder)
            .peekable();
        if rooms.peek().is_some() {
            p.button("本分组标为已读", "", move |c, _| {
                c.tool_mutate(
                    "mark_conversations_read",
                    json!({"folder":folder}),
                    "本分组已标为已读",
                );
            });
            for room in rooms {
                let id = room.id;
                p.button(room.title.clone(), room.preview.clone(), move |c, _| {
                    c.tool_open(id)
                });
            }
        } else {
            p.note("暂无会话", "打开要移动的会话后，可在此调整分组");
        }
        self.show_tool(p);
    }

    fn folder_name_form(&mut self, folder: i64, initial: &str) {
        let mut p = Page::new(if folder == 0 {
            "新建会话分组"
        } else {
            "重命名分组"
        });
        let field = p.field("分组名称", initial);
        p.button("保存", "", move |c, f| {
            let name = f[field].trim();
            if name.is_empty() || name.chars().count() > 32 || name == "未分组" {
                return c.tool_error("分组名称须为 1 至 32 个字符，不能使用「未分组」");
            }
            if folder == 0 {
                c.tool_mutate(
                    "create_conversation_folder",
                    json!({"name":name}),
                    "会话分组已创建",
                );
            } else {
                c.tool_mutate(
                    "rename_conversation_folder",
                    json!({"folder":folder,"name":name}),
                    "会话分组已重命名",
                );
            }
        });
        self.show_tool(p);
    }
}

fn reorder_button(p: &mut Page, folder: i64, up: bool) {
    p.button(
        if up { "上移分组" } else { "下移分组" },
        "",
        move |c, _| {
            c.tool_mutate(
                "reorder_conversation_folder",
                json!({"folder":folder,"up":up}),
                "已调整分组顺序",
            );
        },
    );
}

fn notification_label(room: &Room) -> String {
    match room.notification_level {
        1 if room.readers == Readers::Group => "仅提及".into(),
        2 if room.mute_until == 0 => "永久免打扰".into(),
        2 if room.mute_until > Utc::now().timestamp_millis() => {
            DateTime::from_timestamp_millis(room.mute_until).map_or_else(
                || "免打扰".into(),
                |until| {
                    format!(
                        "免打扰至 {}",
                        until.with_timezone(&Local).format("%m-%d %H:%M")
                    )
                },
            )
        }
        _ => "全部通知".into(),
    }
}
