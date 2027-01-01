use super::{join::format_token, room::Event as RoomEvent, *};
use iced::widget::column;

pub(super) struct Governance {
    pub(super) data: Value,
    hours: String,
    uses: String,
}

impl Default for Governance {
    fn default() -> Self {
        Self {
            data: Value::Null,
            hours: "24".into(),
            uses: "1".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Event {
    Hours(String),
    Uses(String),
    Copy(String),
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        RoomEvent::Governance(event).into()
    }
}

fn operation(name: &str) -> &str {
    match name {
        "issue" => "生成临时邀请码",
        "revoke" => "撤销临时邀请码",
        "ban" => "封禁成员",
        "unban" => "解除封禁",
        "accept" => "通过入群申请",
        "reject" => "拒绝入群申请",
        "create_group_invite" => "生成长期邀请码",
        "revoke_group_invite" => "撤销长期邀请码",
        "require_approval" => "开启审批",
        "open_join" => "关闭审批",
        "rename" => "修改群名",
        "description" => "修改简介",
        "announcement" => "修改公告",
        "pin" => "置顶消息",
        "unpin" => "取消置顶",
        "mute_all" => "全员禁言",
        "unmute_all" => "解除全员禁言",
        "mute" => "成员禁言",
        "unmute" => "解除禁言",
        "promote" => "设为管理员",
        "demote" => "取消管理员",
        "transfer" => "转让群主",
        "remove" => "移除成员",
        "leave" => "退出群聊",
        "invite" => "邀请成员",
        _ => name,
    }
}

impl App {
    pub(super) fn governance_update(&mut self, event: Event) -> Task<Action> {
        let state = &mut self.people.room.governance;
        match event {
            Event::Hours(s) => state.hours = s,
            Event::Uses(s) => state.uses = s,
            Event::Copy(code) => {
                self.notify("邀请码已复制");
                return iced::clipboard::write(format_token(&code));
            }
        }
        Task::none()
    }

    pub(super) fn governance_page(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().dialog;
        let state = &self.people.room.governance;
        let room = self.people.room.id;
        let ready = self.room_ready();
        let request = |mut params: Value| {
            params["conversation"] = json!(room);
            Action::from(RoomEvent::Do("group_governance", params))
        };
        let issue = match (state.hours.parse::<u32>(), state.uses.parse::<u32>()) {
            (Ok(h @ 1..=720), Ok(n @ 1..=10000)) if ready => Some(request(
                json!({"action":"issue","seconds":h*3600,"max_uses":n}),
            )),
            _ => None,
        };
        let mut page = column![
            kit.section_heading("临时邀请码"),
            kit.secondary("有效期 1–720 小时，最多使用 1–10000 次", Size::Meta),
            row![
                kit.input("小时", &state.hours)
                    .on_input(|s| Event::Hours(s).into()),
                kit.text("小时", Size::Body),
                kit.input("次数", &state.uses)
                    .on_input(|s| Event::Uses(s).into()),
                kit.text("次", Size::Body),
                kit.button("生成", Look::Primary).on_press_maybe(issue)
            ]
            .spacing(6)
            .align_y(Center)
        ]
        .spacing(f32::from(sizes.spacing))
        .padding(f32::from(sizes.padding));
        let data = &state.data;
        for invite in items(&data["invites"]) {
            let code = string(&invite["token"]);
            let summary = format!(
                "{} · {}/{} 次\n{} 到期",
                format_token(code),
                number(&invite["uses"]),
                number(&invite["max_uses"]),
                date(&invite["expires_at"], "%m-%d %H:%M")
            );
            let revoke = request(json!({"action":"revoke","token":code}));
            page = page.push(
                row![
                    kit.text(summary, Size::Body).width(Fill),
                    kit.button("复制", Look::Plain)
                        .on_press(Event::Copy(code.into()).into()),
                    kit.button("撤销", Look::PlainDanger)
                        .on_press_maybe(ready.then_some(revoke))
                ]
                .align_y(Center),
            );
        }
        page = page.push(kit.section_heading("封禁名单"));
        if items(&data["bans"]).is_empty() {
            page = page.push(kit.secondary("暂无封禁成员", Size::Meta));
        }
        for ban in items(&data["bans"]) {
            let unban = request(json!({"action":"unban","user":ban["user"]}));
            page = page.push(
                row![
                    kit.text(string(&ban["username"]), Size::Body).width(Fill),
                    kit.button("解除封禁", Look::Plain)
                        .on_press_maybe(ready.then_some(unban))
                ]
                .align_y(Center),
            );
        }
        if let Some(before) = data["next"].as_i64() {
            page = page.push(kit.button("下一页", Look::Plain).on_press_maybe(
                ready.then(|| request(json!({"action":"inspect","before":before}))),
            ));
        }
        page = page.push(
            kit.button("刷新并返回首页", Look::Plain)
                .on_press_maybe(ready.then(|| request(json!({"action":"inspect"})))),
        );
        page = page.push(kit.section_heading("最近 50 条操作"));
        for e in items(&data["events"]) {
            let target = number(&e["target"]);
            let mut line = format!(
                "{}  #{}  {}",
                date(&e["created_at"], "%m-%d %H:%M"),
                number(&e["actor"]),
                operation(string(&e["action"]))
            );
            if target > 0 {
                line.push_str(&format!("  #{target}"));
            }
            page = page.push(kit.secondary(line, Size::Meta));
        }
        kit.scroll(page).width(Fill).height(Fill).into()
    }
}
