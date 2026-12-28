use super::*;
use chat_client::valid_password;

impl Chat {
    pub(super) fn account(&mut self) {
        let mut p = Page::new("账号与安全");
        p.button(
            "个人资料",
            format!("@{} · 修改昵称和个性签名", self.state.username),
            |c, _| {
                c.tool_request(
                    "get_user_profile",
                    json!({"user":c.state.user}),
                    |c, profile| {
                        c.edit_profile(&profile);
                    },
                );
            },
        );
        let user = self.state.user;
        p.button("查看头像", "", move |c, _| {
            c.show_avatar(chat_client::media::Avatar::User(user), 0)
        });
        p.button("更换头像", "选择本地图片", |c, _| {
            c.pick_avatar(None)
        });
        p.danger("清除头像", "恢复默认头像", |c, _| {
            c.confirm(
                "清除头像？",
                "将移除当前账号的头像。",
                |c| {
                    c.tool_mutate("clear_avatar", json!({}), "已清除头像");
                },
            );
        });
        p.button(
            "登录设备",
            "查看登录时间，退出其他设备",
            |c, _| {
                let mut devices = Page::new("登录设备");
                devices.kind = PageKind::LoginDevices { stale: true };
                c.show_tool(devices);
            },
        );
        p.button(
            "修改密码",
            "修改后其他设备需要重新登录",
            |c, _| c.password_form(),
        );
        p.danger(
            "注销账号",
            "永久删除账号，无法恢复",
            |c, _| c.deletion_form(),
        );
        self.show_tool(p);
    }

    fn edit_profile(&mut self, profile: &Value) {
        let mut p = Page::new("个人资料");
        p.note(
            "账号",
            format!("@{} · ID {}", self.state.username, self.state.user),
        );
        let nick = p.field("昵称", profile["nickname"].as_str().unwrap_or_default());
        let bio = p.field(
            "个性签名",
            profile["signature"].as_str().unwrap_or_default(),
        );
        p.button("保存资料", "", move |c, f| {
            let nickname = f[nick].trim();
            let signature = &f[bio];
            if nickname.chars().count() > 32 || signature.chars().count() > 128 {
                return c.tool_error("昵称最多 32 个字符，个性签名最多 128 个字符");
            }
            c.tool_mutate(
                "set_user_profile",
                json!({"nickname":nickname,"signature":signature}),
                "个人资料已保存",
            );
        });
        self.show_tool(p);
    }

    pub(crate) fn login_sessions_changed(&mut self) {
        if let Some(page) = self
            .tools
            .history
            .iter_mut()
            .find(|page| matches!(page.kind, PageKind::LoginDevices { .. }))
        {
            page.kind = PageKind::LoginDevices { stale: true };
            self.refresh_login_devices();
        }
    }

    // 设备页被确认框遮住或上一轮查询尚未返回时，只记录这次变化。
    pub(super) fn refresh_login_devices(&mut self) -> bool {
        if self.tools.request.is_some() {
            return false;
        }
        let Some(PageKind::LoginDevices { stale }) =
            self.tools.history.last_mut().map(|page| &mut page.kind)
        else {
            return false;
        };
        if !std::mem::take(stale) {
            return false;
        }
        self.tool_request("list_login_sessions", json!({}), |c, result| {
            c.replace_tool(Self::login_devices(&result));
        });
        true
    }

    fn login_devices(result: &Value) -> Page {
        let mut p = Page::new("登录设备");
        p.kind = PageKind::LoginDevices { stale: false };
        let mut others = false;
        for device in result["sessions"].as_array().into_iter().flatten() {
            let Some(id) = device["id"].as_i64().filter(|&id| id > 0) else {
                continue;
            };
            let name = device["device_name"].as_str().unwrap_or("未知设备");
            let client = device["client_type"].as_str().unwrap_or_default();
            let created = local_time(&device["created_at"]);
            let last = local_time(&device["last_seen"]);
            let detail = format!("{client} · 登录于 {created}\n最近活动 {last}");
            if device["current"] == true {
                p.note(format!("当前设备 · {name}"), detail);
            } else if device["current"] == false {
                others = true;
                let title = format!("退出「{name}」的登录？");
                p.danger(format!("退出设备 · {name}"), detail, move |c, _| {
                    c.confirm(title.clone(), "此设备需要重新登录。", move |c| {
                        c.tool_mutate("revoke_login_session", json!({"session":id}), "已退出设备");
                    });
                });
            }
        }
        if others {
            p.danger("退出其他设备", "保留当前登录", |c, _| {
                c.confirm(
                    "退出所有其他设备？",
                    "只有当前设备会保持登录。",
                    |c| {
                        c.tool_mutate("revoke_other_login_sessions", json!({}), "已退出其他设备");
                    },
                );
            });
        } else {
            p.note("其他设备", "没有其他已登录的设备");
        }
        p
    }

    fn password_form(&mut self) {
        let mut p = Page::new("修改密码");
        let old = p.secret("当前密码");
        let new = p.secret("新密码");
        let repeat = p.secret("确认新密码");
        p.button(
            "修改密码",
            "其他设备将退出登录",
            move |c, f| {
                if !valid_password(&f[old]) || !valid_password(&f[new]) {
                    return c.tool_error("请输入当前密码和新密码，密码不能超过 72 个 UTF-8 字节");
                }
                if f[new] != f[repeat] {
                    return c.tool_error("两次输入的新密码不一致");
                }
                c.tool_mutate(
                    "change_password",
                    json!({"current_password":f[old],"new_password":f[new]}),
                    "密码已修改，已退出其他设备",
                );
            },
        );
        self.show_tool(p);
    }

    fn deletion_form(&mut self) {
        let mut p = Page::new("确认注销账号");
        p.note(format!("永久删除 @{}", self.state.username),
            "好友关系、收藏和草稿将被删除。你将退出群聊和频道，所拥有的群聊会转让给其他成员或解散，所拥有的频道将被删除。已发消息可能保留，并显示为「已注销用户」。");
        let password = p.secret("输入当前密码确认注销");
        p.danger("永久注销", "此操作无法撤销", move |c, f| {
            if !valid_password(&f[password]) {
                return c.tool_error("请输入当前密码，密码不能超过 72 个 UTF-8 字节");
            }
            c.tool_mutate(
                "delete_account",
                json!({"password":f[password]}),
                "已注销账号",
            );
        });
        self.show_tool(p);
    }
}

pub(super) fn local_time(timestamp: &Value) -> String {
    timestamp
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "未知".into())
}
