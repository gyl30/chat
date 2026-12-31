mod bots;
pub(super) use bots::Bots;
mod contacts;
mod group;
pub(super) mod search;
mod settings;

use super::*;
use crate::view::*;
use iced::{
    Center, Fill,
    widget::{column, container, row, scrollable, space, text},
};

fn card<'a>(content: impl Into<Ui<'a>>) -> Ui<'a> {
    container(content)
        .padding(16)
        .width(Fill)
        .style(|theme| panel(surface(theme), 12.))
        .into()
}

impl App {
    pub fn panels(&self) -> Ui<'_> {
        let (title, body) = match self.page {
            Page::Bots => ("机器人", self.bot_page()),
            Page::Channels => ("频道", self.channel_page()),
            Page::Contacts => ("联系人", self.contacts()),
            Page::Person(user) => ("好友资料", self.person(user)),
            Page::Settings => ("个人设置", self.settings()),
            Page::NewGroup => ("创建或加入群聊", self.new_group()),
            Page::Details => (
                if self.access(self.timeline.id).channel() {
                    "频道设置"
                } else {
                    "会话设置"
                },
                self.details(),
            ),
            Page::Search => ("搜索聊天记录", self.search(false)),
            Page::Bookmarks => ("我的收藏", self.search(true)),
            Page::Forward(mid) => ("转发到", self.forward(mid)),
            Page::Poll => ("发起投票", self.poll()),
            Page::Voters => ("投票人", self.voters()),
            Page::Bundle => ("合并聊天记录", self.bundle()),
            Page::Chat => return self.chat(),
        };
        container(
            column![
                row![
                    heading(title),
                    space::horizontal(),
                    link("返回聊天", Action::Show(Page::Chat))
                ]
                .align_y(Center),
                scrollable(container(body).width(Fill).padding([0, 10]))
                    .id("panels")
                    .height(Fill),
            ]
            .spacing(20),
        )
        .padding(24)
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn forward(&self, mid: i64) -> Ui<'_> {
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
                        Action::Post(if mid == 0 {
                            json!({"conversation":c["id"],"bundle":self.timeline.selection})
                        } else {
                            json!({"conversation":c["id"],"forward":mid})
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
