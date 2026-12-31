use super::*;
use iced::widget::{button, checkbox, column};

#[derive(serde::Deserialize)]
struct Bot {
    id: i64,
    conversation: i64,
    name: String,
    description: String,
    active: bool,
    can_receive: bool,
    can_upload: bool,
}

#[derive(Default)]
pub(crate) struct Bots {
    entries: Vec<Bot>,
    pub name: String,
    pub description: String,
    pub receive: bool,
    pub upload: bool,
    pub busy: bool,
    pub secret: Option<String>,
}

impl Bots {
    fn valid(&self) -> bool {
        (1..=32).contains(&self.name.trim().chars().count())
            && self.description.trim().chars().count() <= 128
    }
}

impl App {
    pub(crate) fn create_bot(&mut self) {
        let bots = &self.bots;
        if bots.valid() {
            self.manage_bot(
                "create_bot",
                json!({
                    "name": bots.name.trim(),
                    "description": bots.description.trim(),
                    "can_receive": bots.receive,
                    "can_upload": bots.upload
                }),
            );
        }
    }

    pub(crate) fn manage_bot(&mut self, method: &'static str, params: Value) {
        self.confirm = None;
        if self.connected
            && self.page == Page::Bots
            && !self.bots.busy
            && self.bots.secret.is_none()
        {
            self.info.clear();
            self.bots.busy = self.submit(Command::Call(method, params));
        }
    }

    pub(crate) fn receive_bots(&mut self, method: &str, mut reply: Value) {
        if method == "list_bots" {
            match serde_json::from_value(reply["bots"].take()) {
                Ok(entries) => self.bots.entries = entries,
                Err(_) => self.info = "机器人列表格式无效".into(),
            }
            return;
        }
        self.bots.busy = false;
        if method != "revoke_bot_token" {
            self.bots.secret = reply["token"].as_str().map(str::to_owned);
            if self.bots.secret.is_none() {
                self.info = "未收到机器人密钥，请重新生成".into();
            }
        }
        if method == "create_bot" {
            self.bots.name.clear();
            self.bots.description.clear();
            self.submit(Command::Refresh);
        }
        self.call("list_bots", json!({}));
    }

    pub(super) fn bot_page(&self) -> Ui<'_> {
        let bots = &self.bots;
        let mut list = column![].spacing(12);
        if bots.secret.is_some() {
            list = list.push(card(
                column![
                    hint("离开此页后无法查看新密钥，请先复制并妥善保存。"),
                    btn("复制新密钥", Action::CopyBotToken)
                ]
                .spacing(10),
            ));
        } else {
            let valid = !bots.busy && self.connected && bots.valid();
            list = list.push(card(
                column![
                    heading("创建机器人"),
                    input("名称，最多 32 个字符", &bots.name, Field::BotName),
                    input("描述（可选）", &bots.description, Field::BotDescription),
                    checkbox(bots.receive)
                        .label("允许接收我的消息")
                        .on_toggle(Action::BotReceive),
                    checkbox(bots.upload)
                        .label("允许发送图片和文件")
                        .on_toggle(Action::BotUpload),
                    button("创建机器人").on_press_maybe(valid.then_some(Action::CreateBot))
                ]
                .spacing(10),
            ));
        }
        for bot in &bots.entries {
            let mut details = column![heading(format!("{}  #{}", bot.name, bot.id))].spacing(8);
            if !bot.description.is_empty() {
                details = details.push(text(&bot.description));
            }
            let state = if bot.active { "已启用" } else { "已撤销" };
            let direction = if bot.can_receive {
                "双向消息"
            } else {
                "仅汇报"
            };
            let media = if bot.can_upload {
                "允许附件"
            } else {
                "仅文字"
            };
            details = details.push(hint(format!("{state} · {direction} · {media}")));
            if bots.secret.is_none() && !bots.busy {
                let mut actions =
                    row![link("打开私聊", Action::Open(bot.conversation, None))].spacing(12);
                if self.connected {
                    let id = json!({"bot_id":bot.id});
                    actions = actions.push(link(
                        "重新生成密钥",
                        Action::Confirm(
                            "重新生成后原密钥将立即失效。",
                            "rotate_bot_token",
                            id.clone(),
                        ),
                    ));
                    if bot.active {
                        actions = actions.push(link(
                            "撤销密钥",
                            Action::Confirm(
                                "撤销密钥后机器人将无法收发消息。",
                                "revoke_bot_token",
                                id,
                            ),
                        ));
                    }
                }
                details = details.push(actions);
            }
            list = list.push(card(details));
        }
        list.into()
    }
}
