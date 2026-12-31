use super::*;
use crate::media::MediaAction;
use iced::widget::column;

impl Form {
    pub(crate) fn clear_passwords(&mut self) {
        self.current_password.clear();
        self.new_password.clear();
        self.repeat_password.clear();
    }
}

impl App {
    pub(crate) fn change_password(&mut self) {
        if !chat_protocol::valid_password(&self.form.current_password)
            || !chat_protocol::valid_password(&self.form.new_password)
        {
            self.info = "请输入当前密码和新密码，密码不能超过 72 个 UTF-8 字节".into();
        } else if self.form.new_password != self.form.repeat_password {
            self.info = "两次输入的新密码不一致".into();
        } else {
            let params = json!({"current_password":self.form.current_password,"new_password":self.form.new_password});
            if self.submit(Command::Call("change_password", params)) {
                self.info.clear();
                self.form.clear_passwords();
            }
        }
    }

    pub(crate) fn can_retry_pending(&self, pending: &Pending) -> bool {
        pending.failure().is_some() && self.can_post_to(number(&pending.params["conversation"]))
    }

    pub(crate) fn pending_row(&self, pending: &Pending) -> Ui<'static> {
        let mut row = row![hint(clip(&pending.preview(), 22)), space::horizontal()]
            .align_y(Center)
            .spacing(8);
        if let Some(created) = pending.created {
            row = row.push(hint(date(&created.into(), "%m/%d %H:%M")));
        }
        row = row.push(hint(pending.status()));
        if self.can_retry_pending(pending) {
            row = row.push(link("重试", Action::Retry(pending.id)));
        }
        if pending.removable() {
            row = row.push(link("移除", Action::Remove(pending.id)));
        }
        row.into()
    }

    pub(super) fn settings(&self) -> Ui<'_> {
        let f = &self.form;
        let profile = column![
            row![
                heading(format!("个人资料　@{}", self.account.username)),
                space::horizontal(),
                link("机器人", Action::Show(Page::Bots)),
                link("退出登录", Action::Logout)
            ]
            .align_y(Center),
            self.avatar_tools(false),
            input("昵称", &f.nickname, Field::Nickname),
            input("个性签名", &f.signature, Field::Signature),
            btn(
                "保存资料",
                Action::Call(
                    "set_user_profile",
                    json!({"nickname":f.nickname,"signature":f.signature})
                )
            )
        ]
        .spacing(12);
        let mut devices = column![
            row![
                heading("登录设备"),
                space::horizontal(),
                danger("退出其他设备", "revoke_other_login_sessions", json!({}))
            ]
            .align_y(Center)
        ]
        .spacing(12);
        for s in &self.data.devices {
            let action = if s["current"] == true {
                hint("当前设备")
            } else {
                danger(
                    "退出设备",
                    "revoke_login_session",
                    json!({"session":s["id"]}),
                )
            };
            devices = devices.push(
                row![
                    text(format!(
                        "{}   {}",
                        string(&s["device_name"]),
                        string(&s["client_type"])
                    ))
                    .size(15),
                    space::horizontal(),
                    hint(date(&s["last_seen"], "%Y/%m/%d  %H:%M")),
                    action
                ]
                .spacing(12)
                .align_y(Center),
            );
        }
        let password = column![
            heading("账号安全"),
            input("当前密码", &f.current_password, Field::CurrentPassword).secure(true),
            input("新密码", &f.new_password, Field::NewPassword).secure(true),
            input("确认新密码", &f.repeat_password, Field::RepeatPassword)
                .secure(true)
                .on_submit(Action::ChangePassword),
            row![
                btn("修改密码", Action::ChangePassword),
                space::horizontal(),
                danger(
                    "永久注销账号",
                    "delete_account",
                    json!({"password":f.current_password})
                )
            ]
            .align_y(Center)
        ]
        .spacing(12);
        let mut list = column![
            card(profile),
            card(self.appearance_tools()),
            card(
                row![
                    heading("界面缩放"),
                    hint("重启后生效"),
                    space::horizontal(),
                    iced::widget::pick_list(UiScale::ALL, Some(self.next_scale), Action::Scale)
                ]
                .spacing(10)
                .align_y(Center)
            ),
            card(
                column![
                    iced::widget::checkbox(self.control_enter)
                        .label("按 Ctrl+Enter 发送消息")
                        .on_toggle(Action::ControlEnter),
                    hint("默认按 Enter 发送，Shift+Enter 换行。启用后，Enter 也会换行。"),
                    iced::widget::checkbox(self.reduce_motion)
                        .label("减少动态效果")
                        .on_toggle(Action::ReduceMotion),
                    hint("Rust 客户端共用此偏好。当前界面的菜单和滚动定位均为即时切换。")
                ]
                .spacing(6)
            ),
            card(self.notification_tools()),
            card(
                row![
                    heading("图片缓存"),
                    hint("保存在本机，查看过的图片不必重新下载"),
                    space::horizontal(),
                    btn("清除图片缓存", Action::Media(MediaAction::ClearPictures))
                ]
                .spacing(10)
                .align_y(Center)
            ),
            card(devices),
            card(password)
        ]
        .spacing(15);
        if !self.data.blocks.is_empty() {
            let mut blocked = column![heading("已屏蔽用户")].spacing(8);
            for user in &self.data.blocks {
                blocked = blocked.push(
                    row![
                        text(name(user)),
                        space::horizontal(),
                        rpc("解除屏蔽", "unblock_user", json!({"user":user["id"]}))
                    ]
                    .align_y(Center),
                );
            }
            list = list.push(card(blocked));
        }
        if let Some(tasks) = self.file_tasks(None) {
            list = list.push(card(tasks))
        }
        if !self.pending.is_empty() {
            let mut outbox = column![heading("本地发件箱")].spacing(10);
            for p in &self.pending {
                outbox = outbox.push(self.pending_row(p));
            }
            list = list.push(card(outbox))
        }
        list.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outbox_actions_follow_connection_delivery_and_room_access() {
        use chat_client::OutboxState;
        let mut app = App {
            user: 1,
            connected: true,
            pending: vec![Pending {
                id: 8,
                params: json!({"conversation":7,"text":"排队消息"}),
                state: OutboxState::Sending,
                created: None,
            }],
            ..Default::default()
        };
        app.data.conversations = vec![json!({"id":7,"kind":"group"})];
        assert!(!app.permits(&Action::Retry(8)));
        assert!(!app.permits(&Action::Remove(8)));
        app.pending[0].state = OutboxState::Queued;
        assert!(!app.permits(&Action::Retry(8)));
        assert!(app.permits(&Action::Remove(8)));
        app.pending[0].state = OutboxState::Failed("发送失败".into());
        assert!(app.permits(&Action::Retry(8)));
        app.connected = false;
        assert!(!app.permits(&Action::Retry(8)));
        assert!(app.permits(&Action::Remove(8)));
        app.connected = true;
        app.data.conversations[0]["group_muted"] = true.into();
        assert!(!app.permits(&Action::Retry(8)));
        app.pending.clear();
        assert!(!app.permits(&Action::Remove(8)));
    }

    #[test]
    fn changing_password_needs_confirmation_and_leaving_settings_discards_secrets() {
        let mut app = App {
            user: 1,
            page: Page::Settings,
            ..App::default()
        };
        let _ = app.update(Action::Input(Field::CurrentPassword, "old".into()));
        let _ = app.update(Action::Input(Field::NewPassword, "new".into()));
        let _ = app.update(Action::Input(Field::RepeatPassword, "old".into()));
        let _ = app.update(Action::ChangePassword);
        assert_eq!(app.info, "两次输入的新密码不一致");
        let _ = app.update(Action::Open(42, None));
        assert!(app.form.current_password.is_empty());
        assert!(app.form.new_password.is_empty());
        assert!(app.form.repeat_password.is_empty());
    }
}
