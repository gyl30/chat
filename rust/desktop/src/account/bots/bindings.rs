use super::*;
use iced::widget::column;

#[derive(Default)]
pub(super) struct Bindings {
    pub bot: i64,
    pub data: Value,
    pub selected: i64,
    pub alias: String,
    pub receive: bool,
    pub send: bool,
    pub upload: bool,
}

impl Bindings {
    pub fn rows(&self) -> Vec<String> {
        items(&self.data["targets"])
            .iter()
            .map(|room| row_id(number(&room["conversation"])))
            .collect()
    }

    fn binding(&self, id: i64) -> Option<&Value> {
        items(&self.data["bindings"])
            .iter()
            .find(|b| number(&b["conversation"]) == id)
    }

    fn channel(&self) -> bool {
        items(&self.data["targets"])
            .iter()
            .any(|room| number(&room["conversation"]) == self.selected && room["channel"] == true)
    }

    pub fn select(&mut self, id: i64, bot: &Value) {
        self.selected = id;
        let bound = self.binding(id).cloned().unwrap_or_default();
        self.alias = bound["alias"]
            .as_str()
            .map_or_else(|| format!("bot_{}", self.bot), str::to_owned);
        self.receive = !self.channel()
            && bound["can_receive"]
                .as_bool()
                .unwrap_or(bot["can_receive"] == true);
        self.send = bound["can_send"] != false;
        self.upload = bound["can_upload"] == true;
    }

    pub fn request(&self) -> Value {
        json!({"bot_id":self.bot,"conversation":self.selected,"alias":self.alias,
            "can_receive":self.receive,"can_send":self.send,"can_upload":self.send && self.upload})
    }
}

impl App {
    pub(super) fn load_bindings(&mut self, id: i64) -> Task<Action> {
        let turn = self.account.begin();
        let bots = &mut self.account.bots;
        bots.attempt = Attempt(Some(turn));
        bots.status.clear();
        if bots.bindings.is_none() {
            bots.bindings = Some(Bindings {
                bot: id,
                ..Default::default()
            });
            self.pick_row(None);
        }
        self.request("list_bot_bindings", json!({"bot_id":id}), move |result| {
            Event::Bindings(turn, result).into()
        })
    }

    pub(super) fn bindings_view<'a>(&'a self, panel: &'a Bindings) -> Ui<'a> {
        let kit = self.kit();
        let bots = &self.account.bots;
        let Some(bot) = bots.list.iter().find(|b| number(&b["id"]) == panel.bot) else {
            return self.kit().text("机器人不可用", Size::Body).into();
        };
        let idle = bots.idle();
        let ready = idle && panel.selected > 0;
        let rows = items(&panel.data["targets"])
            .iter()
            .enumerate()
            .map(|(index, room)| {
                let id = number(&room["conversation"]);
                let kind = if room["channel"] == true {
                    "频道"
                } else {
                    "群组"
                };
                let mut label = format!("{kind} · {}  #{id}", string(&room["title"]));
                if let Some(binding) = panel.binding(id) {
                    label.push_str(&format!("  ·  已授权 @{}", string(&binding["alias"])));
                }
                let label = kit.tinted(label, Size::Body, kit.colors().text);
                let row = press(container(label).center_y(Fill))
                    .width(Fill)
                    .height(Kit::wrapped_line(kit.px(Size::Body)))
                    .padding([0, 3])
                    .on_press_maybe(idle.then(|| Event::Select(id).into()));
                self.list_row(row, row_id(id), index == 0).into()
            });
        let valid = !panel.alias.is_empty()
            && panel
                .alias
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let save = kit
            .button("保存授权", Look::Plain)
            .width(Fill)
            .on_press_maybe(
                (ready && valid).then(|| Event::Change(Change::Bind(panel.bot)).into()),
            );
        let remove = kit
            .button("撤销授权", Look::Plain)
            .width(Fill)
            .on_press_maybe((ready && panel.binding(panel.selected).is_some()).then(|| {
                Action::Ask(Confirm::new(
                    "撤销授权",
                    "机器人将停止在此会话中收发消息。",
                    "撤销授权",
                    Event::Change(Change::Unbind(panel.bot, panel.selected)).into(),
                ))
            }));
        let message = if !bots.status.is_empty() {
            bots.status.as_str()
        } else if !idle {
            "正在更新授权…"
        } else if !ready {
            "暂无可管理的群组或频道。"
        } else if panel.channel() {
            "机器人将以频道所有者身份发布，不能读取频道消息。"
        } else {
            "仅接收授权后的新消息。机器人全局权限优先。"
        };
        let spacing = f32::from(kit.metrics().dialog.spacing);
        let body = column![
            kit.scroll(column(rows)).id(LIST).width(Fill).height(Fill),
            kit.input("别名（1 至 32 位字母、数字或下划线）", &panel.alias)
                .on_input(|alias| Event::Alias(alias).into()),
        ]
        .push((!panel.channel()).then(|| {
            kit.checkbox(
                "接收以 @别名 开头的群消息及对机器人的回复",
                panel.receive,
                (ready && bot["can_receive"] == true)
                    .then(|| Event::Receive(!panel.receive).into()),
            )
        }))
        .push(kit.checkbox(
            "允许发送消息",
            panel.send,
            ready.then(|| Event::Send(!panel.send).into()),
        ))
        .push(
            kit.checkbox(
                "允许发送图片和文件",
                panel.upload,
                (ready && panel.send && bot["can_upload"] == true)
                    .then(|| Event::Upload(!panel.upload).into()),
            ),
        )
        .push(row![save, remove].spacing(spacing))
        .push(passage(kit, message, Size::Body))
        .spacing(spacing)
        .padding(MARGIN);
        let title = format!("群组与频道 · {}", string(&bot["name"]));
        kit.dialog_box(
            column![kit.dialog_title(title, Some(Event::Back.into())), body],
            WIDTH,
            490.,
        )
    }
}
