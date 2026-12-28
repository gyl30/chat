use super::*;
use super::{
    account::local_time,
    contacts::{identity, people},
};
use std::collections::BTreeSet;

impl Chat {
    pub(super) fn groups(&mut self) {
        let mut p = Page::new("群聊");
        p.button("创建群聊", "选择要邀请的好友", |c, _| {
            pick_contacts(c, None, BTreeSet::new());
        });
        let code = p.field("群邀请码", "");
        p.button("加入群聊", "输入 8 位邀请码", move |c, f| {
            let token = f[code].replace([' ', '-'], "").to_ascii_uppercase();
            if token.len() != 8
                || !token
                    .bytes()
                    .all(|b| b"23456789ABCDEFGHJKMNPQRSTUVWXYZ".contains(&b))
            {
                return c.tool_error("请输入有效的 8 位邀请码");
            }
            c.tool_request(
                "join_group",
                json!({"token":token}),
                |c, result| match result["state"].as_str() {
                    Some("pending") => c.tool_done("已提交申请，等待管理员审批"),
                    Some("joined" | "member") => open_group(c, result),
                    _ => c.tool_error("未能确认入群状态"),
                },
            );
        });
        for room in self.state.rooms.iter().filter(|r| !r.hidden) {
            if room.readers == Readers::Group {
                let id = room.id;
                p.button(&room.title, "查看群资料", move |c, _| c.group(id));
            }
        }
        self.show_tool(p);
    }

    pub(super) fn group(&mut self, id: i64) {
        let Some(room) = self
            .state
            .rooms
            .iter()
            .find(|r| r.id == id && r.readers == Readers::Group)
        else {
            return self.tool_error("群聊不可用");
        };
        let mut p = Page::new(format!("群资料 · {}", room.title));
        p.button("打开群聊", &room.subtitle, move |c, _| c.tool_open(id));
        p.button("查看群头像", "", move |c, _| {
            c.show_avatar(chat_client::media::Avatar::Group(id), 0)
        });
        if !room.announcement.is_empty() {
            p.note("群公告", &room.announcement);
        }
        if !room.description.is_empty() {
            p.note("群简介", &room.description);
        }
        if room.group_muted {
            p.note("全员禁言中", "仅群主和管理员可以发言");
        }
        p.button("群成员", "查看成员资料与权限", move |c, _| {
            c.tool_request("get_members", json!({"conversation":id}), move |c, r| {
                members(c, id, &r["members"])
            });
        });
        if room.manager {
            group_controls(&mut p, room);
        }
        let title = room.title.clone();
        if room.speech_role == 2 {
            p.danger(
                "解散群聊",
                "所有成员将失去群聊和聊天记录",
                move |c, _| {
                    c.confirm(
                        format!("解散群聊「{title}」？"),
                        "群聊和聊天记录将被永久删除，此操作无法撤销。",
                        move |c| {
                            c.tool_mutate(
                                "dissolve_group",
                                json!({"conversation":id}),
                                "已解散群聊",
                            );
                        },
                    );
                },
            );
        } else {
            p.danger("退出群聊", "", move |c, _| {
                c.confirm(
                    format!("退出群聊「{title}」？"),
                    "将无法继续访问本群，重新加入后无法查看之前的消息。",
                    move |c| {
                        c.tool_mutate("leave_group", json!({"conversation":id}), "已退出群聊");
                    },
                );
            });
        }
        self.show_tool(p);
    }
}

fn open_group(c: &mut Chat, result: Value) {
    if let Some(id) = result["conversation"].as_i64().filter(|&id| id > 0) {
        c.tool_open(id);
    } else {
        c.tool_error("群聊不可用");
    }
}

fn pick_contacts(c: &mut Chat, group: Option<i64>, existing: BTreeSet<i64>) {
    c.tool_request("get_contacts", json!({}), move |c, r| {
        let choices = people(&r["users"])
            .filter(|(id, _)| *id != c.state.user && !existing.contains(id))
            .map(|(id, u)| (id, identity(u)))
            .collect();
        let picker = Arc::new(Picker { group, choices });
        c.show_tool(picker.page(Arc::default()));
    });
}

struct Picker {
    group: Option<i64>,
    choices: Vec<(i64, String)>,
}

impl Picker {
    fn page(self: &Arc<Self>, selected: Arc<BTreeSet<i64>>) -> Page {
        let mut p = Page::new(format!("选择好友 · 已选 {} 人", selected.len()));
        if self.choices.is_empty() {
            p.note("没有可邀请的好友", "可以先在联系人中添加好友。");
            return p;
        }
        if !selected.is_empty() {
            let members = selected.iter().copied().collect::<Vec<_>>();
            if let Some(id) = self.group {
                p.button("邀请入群", "", move |c, _| {
                    c.tool_mutate(
                        "invite_group_members",
                        json!({"conversation":id,"members":members}),
                        "已邀请好友入群",
                    );
                });
            } else {
                p.button("下一步", "设置群聊名称", move |c, _| {
                    let mut p = Page::new("创建群聊");
                    let title = p.field("群聊名称", "");
                    let members = members.clone();
                    p.button(
                        "创建群聊",
                        format!("邀请 {} 位好友", members.len()),
                        move |c, f| {
                            let title = f[title].trim();
                            if title.is_empty() || title.len() > 256 {
                                return c.tool_error("请输入群聊名称，长度不超过 256 字节");
                            }
                            c.tool_request(
                                "create_group",
                                json!({"title":title,"members":members}),
                                open_group,
                            );
                        },
                    );
                    c.show_tool(p);
                });
            }
        }
        for (id, name) in &self.choices {
            let id = *id;
            let picker = self.clone();
            let selected = selected.clone();
            p.button(
                name,
                if selected.contains(&id) {
                    "已选 · 取消选择"
                } else {
                    "选择"
                },
                move |c, _| {
                    let mut next = (*selected).clone();
                    if !next.remove(&id) {
                        next.insert(id);
                    }
                    c.replace_tool(picker.page(Arc::new(next)));
                },
            );
        }
        p
    }
}

fn group_controls(p: &mut Page, room: &Room) {
    let id = room.id;
    p.button(
        "编辑群资料",
        "群名、公告、简介和头像",
        move |c, _| {
            if let Some(room) = c.state.rooms.iter().find(|r| r.id == id && r.manager) {
                c.show_tool(edit_group(room));
            } else {
                c.tool_error("当前没有管理权限");
            }
        },
    );
    p.button(
        "邀请好友",
        "从联系人中选择群成员",
        move |c, _| {
            c.tool_request(
                "get_members",
                json!({"conversation":id}),
                move |c, result| {
                    let existing = people(&result["members"]).map(|(id, _)| id).collect();
                    pick_contacts(c, Some(id), existing);
                },
            );
        },
    );
    p.button(
        "群邀请码",
        "查看、生成或撤销邀请码",
        move |c, _| invite(c, id, false),
    );
    p.button(
        "入群申请",
        "审核待处理的入群申请",
        move |c, _| requests(c, id, None),
    );
    let approval = !room.join_approval;
    p.button(
        if approval {
            "开启入群审批"
        } else {
            "关闭入群审批"
        },
        "适用于通过邀请码加入的用户",
        move |c, _| {
            c.tool_mutate(
                "set_group_join_approval",
                json!({"conversation":id,"required":approval}),
                "入群审批设置已更新",
            );
        },
    );
    let mute = !room.group_muted;
    p.button(
        if mute {
            "全员禁言"
        } else {
            "解除全员禁言"
        },
        "仅限制普通成员",
        move |c, _| {
            c.tool_mutate(
                "set_group_mute",
                json!({"conversation":id,"muted":mute}),
                "全员禁言设置已更新",
            );
        },
    );
    if room.pinned_message.is_some() {
        p.button("取消置顶消息", "", move |c, _| {
            c.tool_mutate(
                "unpin_group_message",
                json!({"conversation":id}),
                "已取消置顶",
            )
        });
    }
}

fn edit_group(room: &Room) -> Page {
    let mut p = Page::new("编辑群资料");
    let id = room.id;
    let title = p.field("群聊名称", &room.title);
    p.button("修改群名", "", move |c, f| {
        let title = f[title].trim();
        if title.is_empty() || title.len() > 256 {
            return c.tool_error("请输入群聊名称，长度不超过 256 字节");
        }
        c.tool_mutate(
            "rename_group",
            json!({"conversation":id,"title":title}),
            "已修改群名",
        );
    });
    for (kind, label, value, method, limit) in [
        (
            ToolKind::Text,
            "群公告",
            &room.announcement,
            "set_group_announcement",
            4096,
        ),
        (
            ToolKind::Field,
            "群简介",
            &room.description,
            "set_group_description",
            256,
        ),
    ] {
        let text = p.row(kind, label, value, None);
        p.button(format!("更新{label}"), "留空可清除", move |c, f| {
            let text = &f[text];
            if text.len() > 4096 || text.chars().count() > limit {
                return c.tool_error(format!("{label}最多 {limit} 个字符，且不超过 4096 字节"));
            }
            c.tool_mutate(
                method,
                json!({"conversation":id,"text":text}),
                "群资料已更新",
            );
        });
    }
    p.button("更换群头像", "选择本地图片", move |c, _| {
        c.pick_avatar(Some(id))
    });
    p.danger("清除群头像", "", move |c, _| {
        c.confirm(
            "清除群头像？",
            "群聊将恢复默认头像。",
            move |c| {
                c.tool_mutate("clear_avatar", json!({"conversation":id}), "已清除群头像");
            },
        )
    });
    p
}

fn invite(c: &mut Chat, id: i64, create: bool) {
    let method = if create {
        "create_group_invite"
    } else {
        "get_group_invite"
    };
    c.tool_request(method, json!({"conversation":id}), move |c, result| {
        let mut p = Page::new("群邀请码");
        if let Some(token) = result["token"].as_str().filter(|s| !s.is_empty()) {
            p.field("邀请码（选中文本即可复制）", token);
            p.danger("撤销邀请码", "", move |c, _| {
                c.confirm(
                    "撤销邀请码？",
                    "原邀请码将立即失效。",
                    move |c| {
                        c.tool_mutate(
                            "revoke_group_invite",
                            json!({"conversation":id}),
                            "已撤销邀请码",
                        );
                    },
                )
            });
        } else {
            p.button(
                "生成邀请码",
                "他人可凭此码申请入群",
                move |c, _| invite(c, id, true),
            );
        }
        if create {
            c.replace_tool(p);
        } else {
            c.show_tool(p);
        }
    });
}

fn requests(c: &mut Chat, id: i64, before: Option<i64>) {
    let mut params = json!({"conversation":id});
    if let Some(before) = before {
        params["before"] = before.into();
    }
    c.tool_request("get_group_join_requests", params, move |c, r| {
        let mut p = Page::new("入群申请");
        let rows = r["requests"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if rows.is_empty() {
            p.note("暂无入群申请", "");
        }
        for row in rows {
            let user = &row["applicant"];
            let Some(uid) = user["id"].as_i64().filter(|&uid| uid > 0) else {
                continue;
            };
            let name = identity(user);
            p.button(name.clone(), local_time(&row["created_at"]), move |c, _| {
                let mut p = Page::new(format!("入群申请 · {name}"));
                p.button("查看名片", "", move |c, _| c.contact_card(uid));
                p.button("同意入群", "", move |c, _| respond(c, id, uid, true));
                p.danger("拒绝入群", "", move |c, _| {
                    c.confirm(
                        "拒绝入群申请？",
                        "将移除这条申请。",
                        move |c| respond(c, id, uid, false),
                    )
                });
                c.show_tool(p);
            });
        }
        if let Some(next) = r["next"]
            .as_i64()
            .filter(|&next| next > 0 && before.is_none_or(|b| next < b))
        {
            p.button("下一页", "", move |c, _| requests(c, id, Some(next)));
        }
        c.show_tool(p);
    });
}

fn respond(c: &mut Chat, id: i64, uid: i64, accept: bool) {
    c.tool_request(
        "respond_group_join_request",
        json!({"conversation":id,"user":uid,"accept":accept}),
        move |c, result| {
            c.tool_done(if result["changed"] != true {
                "申请已处理或已失效"
            } else if accept {
                "已同意入群"
            } else {
                "已拒绝入群"
            });
        },
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Owner,
    Admin,
    Member,
}

impl Role {
    fn from_user(user: &Value) -> Option<Self> {
        match user["role"].as_str()? {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Owner => "群主",
            Self::Admin => "管理员",
            Self::Member => "成员",
        }
    }
}

fn members(c: &mut Chat, id: i64, rows: &Value) {
    let Some(actor) = people(rows)
        .find(|(uid, _)| *uid == c.state.user)
        .and_then(|(_, u)| Role::from_user(u))
    else {
        return c.tool_error("当前不在群内");
    };
    let mut p = Page::new("群成员");
    for (uid, user) in people(rows) {
        let Some(role) = Role::from_user(user) else {
            continue;
        };
        let name = identity(user);
        let mut detail = role.label().to_owned();
        if user["speech_until"] == -1 {
            detail.push_str(" · 永久禁言");
        } else if user["speech_until"]
            .as_i64()
            .is_some_and(|t| t > chrono::Utc::now().timestamp_millis())
        {
            detail.push_str(&format!(" · 禁言至 {}", local_time(&user["speech_until"])));
        }
        if uid == c.state.user {
            p.note(format!("{name}（我）"), detail);
        } else {
            p.button(name.clone(), detail, move |c, _| {
                c.show_tool(member_actions(id, uid, &name, actor, role))
            });
        }
    }
    c.show_tool(p);
}

fn member_actions(id: i64, uid: i64, name: &str, actor: Role, target: Role) -> Page {
    let mut p = Page::new(name);
    p.button("查看名片", "", move |c, _| c.contact_card(uid));
    if target == Role::Owner || actor == Role::Member {
        return p;
    }
    if actor == Role::Owner {
        let admin = target == Role::Admin;
        p.button(
            if admin {
                "取消管理员"
            } else {
                "设为管理员"
            },
            "最多可设置 3 名管理员",
            move |c, _| {
                c.tool_mutate(
                    "set_group_admin",
                    json!({"conversation":id,"user":uid,"admin":!admin}),
                    "管理员权限已更新",
                );
            },
        );
        if admin {
            let title = format!("将群主转让给 {name}？");
            p.danger("转让群主", "", move |c, _| {
                c.confirm(
                    title.clone(),
                    "转让后你将成为管理员。",
                    move |c| {
                        c.tool_mutate(
                            "transfer_group_owner",
                            json!({"conversation":id,"user":uid}),
                            "已转让群主",
                        );
                    },
                )
            });
        }
    }
    if target == Role::Member {
        p.button(
            "成员禁言",
            "设置时长或解除禁言",
            move |c, _| {
                let mut p = Page::new("成员禁言");
                for (label, seconds) in [
                    ("解除禁言", 0),
                    ("10 分钟", 600),
                    ("1 小时", 3600),
                    ("1 天", 86400),
                    ("永久禁言", -1),
                ] {
                    p.button(label, "", move |c, _| {
                        c.tool_mutate(
                            "set_group_member_mute",
                            json!({"conversation":id,"user":uid,"seconds":seconds}),
                            "成员禁言设置已更新",
                        );
                    });
                }
                c.show_tool(p);
            },
        );
    }
    if actor == Role::Owner || target == Role::Member {
        let title = format!("将 {name} 移出群聊？");
        p.danger("移出群聊", "", move |c, _| {
            c.confirm(
                title.clone(),
                "对方将无法继续访问本群。",
                move |c| {
                    c.tool_mutate(
                        "remove_group_member",
                        json!({"conversation":id,"user":uid}),
                        "已移出群聊",
                    );
                },
            )
        });
    }
    p
}
