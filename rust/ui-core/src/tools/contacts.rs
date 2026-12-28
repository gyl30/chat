use super::account::local_time;
use super::*;
use std::{collections::BTreeMap, sync::Arc};

pub(super) fn people(rows: &Value) -> impl Iterator<Item = (i64, &Value)> {
    rows.as_array().into_iter().flatten().filter_map(|u| {
        let id = u["id"].as_i64().filter(|&id| id > 0)?;
        Some((id, u))
    })
}

pub(super) fn person_name(user: &Value) -> &str {
    ["remark", "nickname", "username"]
        .into_iter()
        .filter_map(|key| user[key].as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("用户")
}

pub(super) fn identity(user: &Value) -> String {
    let username = user["username"].as_str().unwrap_or_default();
    let name = person_name(user);
    if name == username {
        format!("@{username}")
    } else {
        format!("{name} · @{username}")
    }
}

fn friends_group(name: &str) -> &str {
    if name.is_empty() {
        "我的好友"
    } else {
        name
    }
}

fn group_name(name: &str) -> bool {
    !name.is_empty() && name != "我的好友" && name.chars().count() <= 32
}

struct Directory {
    contacts: Value,
    requests: Value,
    blocked: Value,
}

fn load_directory(
    c: &mut Chat,
    show: impl FnOnce(&mut Chat, Arc<Directory>) + Send + Sync + 'static,
) {
    c.tool_request("get_contacts", json!({}), move |c, contacts| {
        c.tool_request("get_friend_requests", json!({}), move |c, requests| {
            c.tool_request("list_blocked_users", json!({}), move |c, blocked| {
                show(
                    c,
                    Arc::new(Directory {
                        contacts,
                        requests,
                        blocked,
                    }),
                );
            });
        });
    });
}

impl Chat {
    pub(super) fn contacts(&mut self) {
        load_directory(self, |c, directory| directory.list(c, ""));
    }

    pub(super) fn contact_card(&mut self, id: i64) {
        load_directory(self, move |c, directory| directory.card(c, id));
    }
}

impl Directory {
    fn row(self: &Arc<Self>, p: &mut Page, id: i64, user: &Value, detail: &str) {
        let directory = self.clone();
        p.button(identity(user), detail, move |c, _| directory.card(c, id));
    }

    fn list(self: &Arc<Self>, c: &mut Chat, filter: &str) {
        let mut p = Page::new("联系人");
        let query = p.field("用户名、昵称或好友备注", filter);
        let directory = self.clone();
        p.button("搜索好友", "留空显示全部好友", move |c, f| {
            directory.list(c, f[query].trim());
        });
        let directory = self.clone();
        p.button(
            "添加好友",
            "按用户名或昵称查找用户",
            move |c, f| {
                let query = f[query].trim();
                if query.is_empty() {
                    return c.tool_error("请先输入用户名或昵称");
                }
                let directory = directory.clone();
                c.tool_request("search_users", json!({"query":query}), move |c, result| {
                    directory.users(c, "查找用户", &result["users"]);
                });
            },
        );
        let directory = self.clone();
        let incoming = self.requests["incoming"].as_array().map_or(0, Vec::len);
        p.button(
            "好友申请",
            format!("待处理 {incoming} 条"),
            move |c, _| directory.requests(c),
        );
        let directory = self.clone();
        p.button(
            "好友分组",
            "新建、重命名或删除分组",
            move |c, _| directory.manage_groups(c),
        );
        let directory = self.clone();
        p.button("黑名单", "查看或取消拉黑", move |c, _| {
            directory.users(c, "黑名单", &directory.blocked["users"]);
        });
        let filter = filter.to_lowercase();
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (id, user) in people(&self.contacts["users"]) {
            if ["remark", "nickname", "username"].iter().any(|k| {
                user[*k]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase().contains(&filter))
            }) {
                groups
                    .entry(user["group"].as_str().unwrap_or_default())
                    .or_default()
                    .push((id, user));
            }
        }
        if groups.is_empty() {
            p.note(
                if filter.is_empty() {
                    "暂无好友"
                } else {
                    "没有匹配的好友"
                },
                "",
            );
        }
        for (group, entries) in groups {
            p.note(friends_group(group), format!("{} 位好友", entries.len()));
            for (id, user) in entries {
                let status = if c.presence.is_online(id) {
                    "在线"
                } else {
                    "离线"
                };
                self.row(&mut p, id, user, status);
            }
        }
        c.show_tool(p);
    }

    fn users(self: &Arc<Self>, c: &mut Chat, title: &str, users: &Value) {
        let mut p = Page::new(title);
        if people(users).next().is_none() {
            p.note("暂无用户", "");
        }
        for (id, user) in people(users) {
            self.row(&mut p, id, user, "查看资料");
        }
        c.show_tool(p);
    }

    fn requests(self: &Arc<Self>, c: &mut Chat) {
        let mut p = Page::new("好友申请");
        for (key, title) in [("incoming", "收到的申请"), ("outgoing", "发出的申请")] {
            let rows = self.requests[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            p.note(title, if rows.is_empty() { "暂无申请" } else { "" });
            for row in rows {
                let user = &row["user"];
                if let Some(id) = user["id"].as_i64().filter(|&id| id > 0) {
                    self.row(&mut p, id, user, &local_time(&row["created_at"]));
                }
            }
        }
        c.show_tool(p);
    }

    fn groups(&self) -> impl Iterator<Item = &str> {
        self.contacts["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
    }

    fn manage_groups(&self, c: &mut Chat) {
        let mut p = Page::new("好友分组");
        let name = p.field("新分组名称（最多 32 个字符）", "");
        p.button("新建分组", "", move |c, f| {
            let name = f[name].trim();
            if !group_name(name) {
                return c.tool_error("请输入有效的自定义分组名称");
            }
            c.tool_mutate("create_friend_group", json!({"name":name}), "已新建分组");
        });
        for group in self.groups() {
            let group = group.to_owned();
            p.button(group.clone(), "重命名或删除", move |c, _| {
                edit_group(c, group.clone())
            });
        }
        c.show_tool(p);
    }

    fn card(self: &Arc<Self>, c: &mut Chat, id: i64) {
        let directory = self.clone();
        c.tool_request("get_user_profile", json!({"user":id}), move |c, profile| {
            if profile["id"] != id {
                return c.tool_error("无法获取用户资料");
            }
            let mut p = Page::new("个人名片");
            p.note(identity(&profile), format!("用户 ID {id}"));
            if profile["has_avatar"] == true {
                let revision = profile["avatar_revision"].as_i64().unwrap_or_default();
                p.button("查看头像", "", move |c, _| {
                    c.show_avatar(chat_client::media::Avatar::User(id), revision)
                });
            }
            if let Some(bio) = profile["signature"].as_str().filter(|s| !s.is_empty()) {
                p.note("个性签名", bio);
            }
            let blocked = people(&directory.blocked["users"]).any(|(uid, _)| uid == id);
            if id == c.state.user {
                p.note("这是你", "");
            } else {
                if let Some((_, friend)) =
                    people(&directory.contacts["users"]).find(|(uid, _)| *uid == id)
                {
                    directory.friend_actions(&mut p, id, friend, blocked);
                } else if !blocked {
                    directory.request_actions(&mut p, id);
                }
                if blocked {
                    p.button("取消拉黑", "", move |c, _| {
                        c.tool_mutate("unblock_user", json!({"user":id}), "已取消拉黑")
                    });
                } else {
                    let title = format!("拉黑 {}？", identity(&profile));
                    p.danger("拉黑", "", move |c, _| {
                        c.confirm(
                            title.clone(),
                            "将阻止私聊，并清除双方待处理的好友申请。",
                            move |c| {
                                c.tool_mutate("block_user", json!({"user":id}), "已加入黑名单");
                            },
                        )
                    });
                }
            }
            c.show_tool(p);
        });
    }

    fn request_actions(&self, p: &mut Page, id: i64) {
        let pending = |key: &str| {
            self.requests[key]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["user"]["id"] == id)
        };
        if pending("incoming") {
            p.button("接受好友申请", "", move |c, _| {
                c.tool_mutate(
                    "respond_friend_request",
                    json!({"user":id,"accept":true}),
                    "已添加好友",
                )
            });
            p.danger("拒绝好友申请", "", move |c, _| {
                c.confirm(
                    "拒绝好友申请？",
                    "将移除这条申请。",
                    move |c| {
                        c.tool_mutate(
                            "respond_friend_request",
                            json!({"user":id,"accept":false}),
                            "已拒绝好友申请",
                        );
                    },
                )
            });
        } else if pending("outgoing") {
            p.note("已发送好友申请", "等待对方同意");
        } else {
            p.button("添加好友", "", move |c, _| {
                c.tool_request("send_friend_request", json!({"user":id}), |c, result| {
                    if result["state"] == "incoming_pending" {
                        c.tool_done("对方已向你发出申请，请在好友申请中处理");
                    } else {
                        c.tool_done("已发送好友申请");
                    }
                });
            });
        }
    }

    fn friend_actions(&self, p: &mut Page, id: i64, user: &Value, blocked: bool) {
        if !blocked {
            p.button("发消息", "", move |c, _| {
                c.tool_request(
                    "open_direct_conversation",
                    json!({"user":id}),
                    |c, result| {
                        if let Some(room) = result["conversation"].as_i64().filter(|&id| id > 0) {
                            c.tool_open(room);
                        } else {
                            c.tool_error("无法打开会话");
                        }
                    },
                );
            });
        }
        let remark = p.field("好友备注", user["remark"].as_str().unwrap_or_default());
        p.button("保存备注", "留空可清除备注", move |c, f| {
            let remark = f[remark].trim();
            if remark.chars().count() > 32 {
                return c.tool_error("备注最多 32 个字符");
            }
            c.tool_mutate(
                "set_friend_remark",
                json!({"user":id,"remark":remark}),
                "备注已保存",
            );
        });
        let current = user["group"].as_str().unwrap_or_default();
        let groups: Vec<_> = std::iter::once("")
            .chain(self.groups())
            .filter(|&g| g != current)
            .map(str::to_owned)
            .collect();
        if !groups.is_empty() {
            p.button(
                "移动到分组",
                format!("当前分组 · {}", friends_group(current)),
                move |c, _| {
                    let mut p = Page::new("选择好友分组");
                    for group in &groups {
                        let group = group.clone();
                        p.button(friends_group(&group).to_owned(), "", move |c, _| {
                            c.tool_mutate(
                                "move_friend",
                                json!({"user":id,"group":group}),
                                "已移动好友",
                            );
                        });
                    }
                    c.show_tool(p);
                },
            );
        }
        let title = format!("删除好友 {}？", identity(user));
        p.danger("删除好友", "", move |c, _| {
            c.confirm(
                title.clone(),
                "将解除双方的好友关系。",
                move |c| {
                    c.tool_mutate("remove_contact", json!({"user":id}), "已删除好友");
                },
            )
        });
    }
}

fn edit_group(c: &mut Chat, group: String) {
    let mut p = Page::new("编辑好友分组");
    let name = p.field("分组名称", group.clone());
    let old = group.clone();
    p.button("重命名分组", "", move |c, f| {
        let name = f[name].trim();
        if !group_name(name) {
            return c.tool_error("请输入有效的自定义分组名称");
        }
        c.tool_mutate(
            "rename_friend_group",
            json!({"group":old,"name":name}),
            "已重命名分组",
        );
    });
    p.danger("删除分组", "", move |c, _| {
        let old = group.clone();
        c.confirm(
            format!("删除分组「{group}」？"),
            "组内好友将移回「我的好友」。",
            move |c| {
                c.tool_mutate("delete_friend_group", json!({"group":old}), "已删除分组");
            },
        );
    });
    c.show_tool(p);
}
