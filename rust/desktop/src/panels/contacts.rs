use super::*;
use iced::widget::column;

impl App {
    pub(super) fn contacts(&self) -> Ui<'_> {
        let query = Action::Call("search_users", json!({"query":self.form.search}));
        let mut search = column![
            row![
                input("按用户名查找用户", &self.form.search, Field::Search)
                    .on_submit(query.clone()),
                btn("查找", query)
            ]
            .spacing(10)
            .align_y(Center)
        ]
        .spacing(8);
        for user in &self.data.users {
            let id = number(&user["id"]);
            if id == self.user {
                continue;
            }
            let mut person = row![
                self.avatar(name(user), id, false),
                text(name(user)),
                hint(format!("@{}", string(&user["username"]))),
                space::horizontal()
            ]
            .align_y(Center)
            .spacing(10);
            if find(items(&self.data.contacts["users"]), id).is_null() {
                person = person.push(rpc("添加好友", "send_friend_request", json!({"user":id})));
            } else {
                person = person.push(rpc(
                    "发消息",
                    "open_direct_conversation",
                    json!({"user":id}),
                ));
            }
            search = search.push(person);
        }
        let mut list = column![card(search)].spacing(16);
        let mut requests = column![heading("好友申请")].spacing(9);
        let mut has_requests = false;
        for status in ["incoming", "outgoing"] {
            for request in items(&self.data.requests[status]) {
                has_requests = true;
                let user = &request["user"];
                let id = number(&user["id"]);
                let mut line = row![
                    self.avatar(name(user), id, false),
                    text(name(user)),
                    space::horizontal()
                ]
                .spacing(10)
                .align_y(Center);
                if status == "incoming" {
                    line = line
                        .push(btn(
                            "接受",
                            Action::Call(
                                "respond_friend_request",
                                json!({"user":id,"accept":true}),
                            ),
                        ))
                        .push(rpc(
                            "拒绝",
                            "respond_friend_request",
                            json!({"user":id,"accept":false}),
                        ));
                } else {
                    line = line.push(hint("等待对方确认"));
                }
                requests = requests.push(line)
            }
        }
        if has_requests {
            list = list.push(card(requests));
        }
        let mut friends = column![heading("我的好友")].spacing(10);
        let contacts = items(&self.data.contacts["users"]);
        if contacts.is_empty() {
            friends = friends.push(hint("还没有好友，可通过上方搜索添加。"))
        }
        for u in contacts {
            let id = number(&u["id"]);
            let status = if self.data.presence.is_online(id) {
                "在线"
            } else {
                "离线"
            };
            friends = friends.push(
                row![
                    self.avatar(name(u), id, false),
                    column![
                        text(name(u)),
                        hint(format!("{}　{status}", string(&u["group"])))
                    ],
                    space::horizontal(),
                    link("资料", Action::Show(Dialog::User(id))),
                    rpc("发消息", "open_direct_conversation", json!({"user":id}))
                ]
                .spacing(10)
                .align_y(Center),
            );
        }
        let mut groups = column![
            heading("好友分组"),
            row![
                input("分组名称", &self.form.group, Field::Group),
                rpc(
                    "新建分组",
                    "create_friend_group",
                    json!({"name":self.form.group})
                )
            ]
            .spacing(10)
            .align_y(Center)
        ]
        .spacing(10);
        for g in items(&self.data.contacts["groups"]) {
            groups = groups.push(
                row![
                    text(string(g)),
                    space::horizontal(),
                    rpc(
                        "改为输入的名称",
                        "rename_friend_group",
                        json!({"group":g,"name":self.form.group})
                    ),
                    danger("删除分组", "delete_friend_group", json!({"group":g}))
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        list.push(card(friends)).push(card(groups)).into()
    }

    pub(super) fn person(&self, id: i64) -> Ui<'_> {
        let u = find(items(&self.data.contacts["users"]), id);
        let p = &self.data.profile;
        let mut person = column![
            row![
                self.avatar(name(u), id, false),
                heading(name(u)),
                hint(format!("@{}", string(&u["username"]))),
                space::horizontal(),
                rpc("发消息", "open_direct_conversation", json!({"user":id}))
            ]
            .spacing(10)
            .align_y(Center),
            hint(format!(
                "签名　{}",
                if p["id"] == id {
                    string(&p["signature"])
                } else {
                    ""
                }
            )),
            row![
                input("好友备注", &self.form.remark, Field::Remark),
                rpc(
                    "保存备注",
                    "set_friend_remark",
                    json!({"user":id,"remark":self.form.remark})
                )
            ]
            .spacing(10)
            .align_y(Center),
            heading("移动到分组"),
            rpc("我的好友", "move_friend", json!({"user":id,"group":""})),
        ]
        .spacing(12);
        for g in items(&self.data.contacts["groups"]) {
            person = person.push(rpc(string(g), "move_friend", json!({"user":id,"group":g})))
        }
        person = person.push(
            row![
                link("返回联系人", Action::Show(Dialog::Friends)),
                space::horizontal(),
                danger("屏蔽用户", "block_user", json!({"user":id})),
                danger("删除好友", "remove_contact", json!({"user":id}))
            ]
            .spacing(10),
        );
        card(person)
    }
}
