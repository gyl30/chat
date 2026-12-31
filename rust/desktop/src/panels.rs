mod contacts;
mod group;
pub(super) mod search;
mod settings;

use super::*;
use crate::view::*;
use iced::{
    Center, Fill,
    widget::{column, container, row, space, text},
};

fn card<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    container(content)
        .padding(16)
        .width(Fill)
        .style(|theme| panel(surface(theme), 12.))
        .into()
}

impl App {
    pub fn panel_view(&self, panel: &Panel) -> (Ui<'_>, iced::Size, crate::kit::Side) {
        match *panel {
            Panel::Emoji(tab) => self.emoji_panel(tab),
        }
    }

    pub fn dialog_view<'a>(&'a self, dialog: &'a Dialog) -> Ui<'a> {
        let (title, body) = match dialog {
            Dialog::Link(url) => return self.link_dialog(url),
            Dialog::Confirm(confirm) => return self.confirm_view(confirm),
            Dialog::Prompt(prompt) => return self.prompt_view(prompt),
            Dialog::Channels => ("频道", self.channel_page()),
            Dialog::Friends => ("联系人", self.contacts()),
            &Dialog::User(user) => ("好友资料", self.person(user)),
            Dialog::Settings => ("个人设置", self.settings()),
            Dialog::CreateGroup => ("创建或加入群聊", self.new_group()),
            Dialog::Room(_) => (
                if self.access(self.timeline.id).channel() {
                    "频道设置"
                } else {
                    "会话设置"
                },
                self.details(),
            ),
            Dialog::Search => ("搜索聊天记录", self.search(false)),
            Dialog::Bookmarks => ("我的收藏", self.search(true)),
            Dialog::Forward(messages) => ("转发到", self.forward(messages)),
            Dialog::Poll => ("发起投票", self.poll()),
            Dialog::Voters => ("投票人", self.voters()),
            Dialog::Bundle => ("合并聊天记录", self.bundle()),
            _ => ("", column![].into()),
        };
        let body = self
            .kit()
            .scroll(container(body).width(Fill).padding([0, 10]))
            .id("panels")
            .height(Fill);
        self.kit()
            .list_dialog(title, self.list_height(), body, Vec::new())
    }

    fn forward(&self, messages: &[i64]) -> Ui<'_> {
        let mut list = column![].spacing(10);
        for c in self
            .data
            .conversations
            .iter()
            .filter(|c| c["hidden"] != true && self.posting(c).writable())
        {
            list = list.push(card(
                row![
                    text(name(c)),
                    space::horizontal(),
                    btn(
                        "转发",
                        Action::Post(match messages {
                            [message] => json!({"conversation":c["id"],"forward":message}),
                            _ => json!({"conversation":c["id"],"bundle":messages}),
                        })
                    )
                ]
                .align_y(Center),
            ));
        }
        list.into()
    }

    fn bundle(&self) -> Ui<'_> {
        let mut list = column![].spacing(10);
        for item in &self.bundle {
            let mut entry = column![
                hint(format!(
                    "{}　{}",
                    string(&item["author"]),
                    date(&item["created"], "%m/%d %H:%M")
                )),
                text(string(&item["body"]))
            ]
            .spacing(8);
            if !string(&item["caption"]).is_empty() {
                entry = entry.push(text(string(&item["caption"])))
            }
            if !string(&item["filename"]).is_empty() {
                let pos = item["position"].as_i64();
                let mut controls = row![link(
                    "另存为",
                    Action::Files(files::FileAction::Download(self.bundle_id, pos))
                )]
                .spacing(8);
                if string(&item["media_type"]).starts_with("image/") {
                    controls = controls.push(link(
                        "查看图片",
                        Action::Files(files::FileAction::Preview(self.bundle_id, pos)),
                    ));
                }
                entry = entry.push(controls);
                if let Some(tasks) = self.download_rows(self.bundle_id, pos) {
                    entry = entry.push(tasks);
                }
            }
            list = list.push(card(entry));
        }
        if let Some(p) = &self.next_bundle {
            list = list.push(rpc("继续查看", "get_forwarded_messages", p.clone()));
        }
        list.into()
    }
}
