use super::*;
use iced::widget::column;

impl App {
    fn picker(&self) -> Ui<'_> {
        let mut users = column![hint(format!(
            "选择好友，已选 {} 人",
            self.form.members.len()
        ))]
        .spacing(8);
        for u in items(&self.data.contacts["users"]) {
            let id = number(&u["id"]);
            if self.dialog() == Some(&Dialog::Room(self.timeline.id))
                && !find(&self.data.members, id).is_null()
            {
                continue;
            }
            users = users.push(
                row![
                    self.avatar(name(u), id, false),
                    text(name(u)),
                    space::horizontal(),
                    link(
                        if self.form.members.contains(&id) {
                            "取消选择"
                        } else {
                            "选择"
                        },
                        Action::ToggleMember(id)
                    )
                ]
                .spacing(10)
                .align_y(Center),
            );
        }
        users.into()
    }

    pub(super) fn new_group(&self) -> Ui<'_> {
        column![
            card(column![heading("用邀请码加入"),row![input("邀请码",&self.form.token,Field::Token),
                btn("加入群聊",Action::Call("join_group",json!({"token":self.form.token.replace([' ','-'],"").to_ascii_uppercase()})))].spacing(12).align_y(Center)].spacing(12)),
            card(column![heading("创建群聊"),input("群聊名称",&self.form.title,Field::Title),self.picker(),
                btn("创建群聊",Action::Call("create_group",json!({"title":self.form.title,"members":self.form.members})))].spacing(12))
        ].spacing(16).into()
    }

    pub(super) fn details(&self) -> Ui<'_> {
        let c = self.conversation();
        let id = self.timeline.id;
        let group = c["kind"] == "group";
        let prefs = column![
            heading(if Access::of(c).channel() {
                "会话偏好"
            } else {
                name(c)
            }),
            row![
                rpc(
                    if c["pinned"] == true {
                        "取消置顶"
                    } else {
                        "置顶会话"
                    },
                    "set_conversation_pinned",
                    json!({"conversation":id,"pinned":c["pinned"]!=true})
                ),
                rpc(
                    if c["marked_unread"] == true {
                        "清除未读标记"
                    } else {
                        "标记未读"
                    },
                    "set_unread_mark",
                    json!({"conversation":id,"marked":c["marked_unread"]!=true})
                ),
                rpc(
                    "标为已读",
                    "mark_conversations_read",
                    json!({"conversation":id})
                ),
                rpc("隐藏会话", "hide_conversation", json!({"conversation":id}))
            ]
            .spacing(5),
            row![
                hint("通知"),
                rpc(
                    "全部",
                    "set_notification_level",
                    json!({"conversation":id,"level":0})
                ),
                rpc(
                    "免打扰",
                    "set_notification_level",
                    json!({"conversation":id,"level":2})
                )
            ]
            .extend(group.then(|| rpc(
                "仅提及",
                "set_notification_level",
                json!({"conversation":id,"level":1})
            )))
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(10);
        let mut folders = column![
            row![
                heading("会话分组"),
                space::horizontal(),
                rpc(
                    "移出分组",
                    "move_conversation_to_folder",
                    json!({"folder":0,"conversation":id})
                )
            ]
            .align_y(Center),
            row![
                input("分组名称", &self.form.folder, Field::Folder),
                rpc(
                    "新建分组",
                    "create_conversation_folder",
                    json!({"name":self.form.folder})
                )
            ]
            .align_y(Center)
            .spacing(10)
        ]
        .spacing(10);
        for folder in &self.data.folders {
            let fid = &folder["id"];
            folders = folders.push(
                row![
                    text(string(&folder["name"])),
                    space::horizontal(),
                    rpc(
                        "移入",
                        "move_conversation_to_folder",
                        json!({"folder":fid,"conversation":id})
                    ),
                    rpc(
                        "上移",
                        "reorder_conversation_folder",
                        json!({"folder":fid,"up":true})
                    ),
                    rpc(
                        "下移",
                        "reorder_conversation_folder",
                        json!({"folder":fid,"up":false})
                    ),
                    rpc(
                        "重命名",
                        "rename_conversation_folder",
                        json!({"folder":fid,"name":self.form.folder})
                    ),
                    danger(
                        "删除分组",
                        "delete_conversation_folder",
                        json!({"folder":fid})
                    )
                ]
                .spacing(4)
                .align_y(Center),
            );
        }
        let mut list = column![].spacing(15);
        if Access::of(c).channel() {
            list = list.push(card(self.channel_details()));
        }
        list = list.push(card(prefs)).push(card(folders));
        if group {
            list = list.push(self.group_details());
        }
        if let Some(mid) = c["last"]["id"].as_i64() {
            list = list.push(danger(
                "清空个人聊天记录",
                "clear_history",
                json!({"conversation":id,"through":mid}),
            ));
        }
        list.into()
    }

    fn group_details(&self) -> Ui<'_> {
        let c = self.conversation();
        let id = self.timeline.id;
        let role = number(&c["speech_role"]);
        let f = &self.form;
        let mut list = column![heading("群资料"), hint(string(&c["description"]))].spacing(10);
        if role > 0 {
            list = list.push(self.avatar_tools(true));
            list = list
                .push(
                    row![
                        input("群名", &f.title, Field::Title),
                        rpc(
                            "修改群名",
                            "rename_group",
                            json!({"conversation":id,"title":f.title})
                        )
                    ]
                    .align_y(Center),
                )
                .push(
                    row![
                        input("公告", &f.notice, Field::Notice),
                        rpc(
                            "更新公告",
                            "set_group_announcement",
                            json!({"conversation":id,"text":f.notice})
                        )
                    ]
                    .align_y(Center),
                )
                .push(
                    row![
                        input("群简介", &f.about, Field::About),
                        rpc(
                            "更新简介",
                            "set_group_description",
                            json!({"conversation":id,"text":f.about})
                        )
                    ]
                    .align_y(Center),
                )
                .push(
                    row![
                        rpc(
                            if c["group_muted"] == true {
                                "解除全员禁言"
                            } else {
                                "全员禁言"
                            },
                            "set_group_mute",
                            json!({"conversation":id,"muted":c["group_muted"]!=true})
                        ),
                        rpc(
                            if c["join_approval"] == true {
                                "关闭入群审批"
                            } else {
                                "启用入群审批"
                            },
                            "set_group_join_approval",
                            json!({"conversation":id,"required":c["join_approval"]!=true})
                        )
                    ]
                    .extend(
                        c["pinned_message"]["id"].as_i64().map(|message| {
                            link("取消置顶消息", Action::Unpin { room: id, message })
                        }),
                    )
                    .spacing(8),
                )
                .push(
                    row![
                        hint(format!("邀请码　{}", self.data.invite)),
                        space::horizontal(),
                        rpc(
                            "生成邀请码",
                            "create_group_invite",
                            json!({"conversation":id})
                        ),
                        rpc(
                            "撤销邀请码",
                            "revoke_group_invite",
                            json!({"conversation":id})
                        )
                    ]
                    .align_y(Center)
                    .spacing(8),
                );
            for req in &self.data.join_requests {
                let uid = &req["applicant"]["id"];
                list = list.push(
                    row![
                        text(name(&req["applicant"])),
                        space::horizontal(),
                        rpc(
                            "同意入群",
                            "respond_group_join_request",
                            json!({"conversation":id,"user":uid,"accept":true})
                        ),
                        rpc(
                            "拒绝",
                            "respond_group_join_request",
                            json!({"conversation":id,"user":uid,"accept":false})
                        )
                    ]
                    .align_y(Center),
                );
            }
        }
        list = list.push(heading("群成员"));
        for m in &self.data.members {
            let uid = number(&m["id"]);
            let admin = m["role"] == "admin";
            let mut person = row![
                text(clip(name(m), 12)),
                hint(match string(&m["role"]) {
                    "owner" => "群主",
                    "admin" => "管理员",
                    _ => "成员",
                }),
                space::horizontal()
            ]
            .align_y(Center)
            .spacing(6);
            if uid != self.user && role > 0 && m["role"] != "owner" {
                if role == 2 {
                    person = person
                        .push(rpc(
                            if admin {
                                "取消管理"
                            } else {
                                "设为管理"
                            },
                            "set_group_admin",
                            json!({"conversation":id,"user":uid,"admin":!admin}),
                        ))
                        .push(danger(
                            "转让群主",
                            "transfer_group_owner",
                            json!({"conversation":id,"user":uid}),
                        ));
                }
                if !admin || role == 2 {
                    let muted = number(&m["speech_until"]) != 0;
                    person = person
                        .push(rpc(
                            if muted {
                                "解除禁言"
                            } else {
                                "禁言一小时"
                            },
                            "set_group_member_mute",
                            json!({"conversation":id,"user":uid,"seconds":if muted {0}else{3600}}),
                        ))
                        .push(danger(
                            "移除成员",
                            "remove_group_member",
                            json!({"conversation":id,"user":uid}),
                        ));
                }
            }
            list = list.push(person);
        }
        list = list.push(self.picker()).push(row![
            rpc(
                "邀请好友",
                "invite_group_members",
                json!({"conversation":id,"members":f.members})
            ),
            space::horizontal(),
            if role == 2 {
                danger("解散群聊", "dissolve_group", json!({"conversation":id}))
            } else {
                danger("退出群聊", "leave_group", json!({"conversation":id}))
            }
        ]);
        card(list)
    }
}
