use super::*;
use crate::view::*;
use chat_client::channel::{Channel, ChannelLookup, ChannelPage};
use iced::{
    Center, Fill,
    widget::{column, container, row, space, text},
};

#[derive(Default)]
pub(crate) struct PublishKeys {
    pub channel: i64,
    pub name: String,
    pub secret: Option<String>,
    pub items: Vec<Value>,
}

#[derive(Default)]
pub(crate) struct Channels {
    pub keys: PublishKeys,
    pub title: String,
    pub query: String,
    list: Vec<Channel>,
    filter: String,
    next: i64,
    pub loading: bool,
    pub creating: bool,
    pub show_create: bool,
}

impl Channels {
    fn accept(&mut self, params: &Value, result: Value) -> Result<(), String> {
        let page: ChannelPage = serde_json::from_value(result).map_err(|_| "频道列表格式无效")?;
        if let Some(lookup) = ChannelLookup::from_params(params) {
            lookup.apply(page, &mut self.list, |c| c.conversation);
            return Ok(());
        }
        if params["before"].is_null() {
            self.list.clear();
            self.filter = string(&params["query"]).to_owned();
        } else if params["before"] != self.next || params["query"] != self.filter {
            return Ok(());
        }
        self.list.extend(page.channels);
        self.next = page.next;
        Ok(())
    }
}

impl App {
    pub fn access(&self, id: i64) -> Access {
        Access::of(find(&self.data.conversations, id))
    }

    pub fn channel_page(&self) -> Ui<'_> {
        let channels = &self.channels;
        let run = Action::Browse(false);
        let mut list = column![
            row![
                input(
                    "频道名称或 @channel_编号",
                    &channels.query,
                    Field::ChannelQuery
                )
                .on_submit(run.clone())
                .id("channels"),
                btn("搜索", run),
                link(
                    if channels.show_create {
                        "收起"
                    } else {
                        "创建频道"
                    },
                    Action::ToggleCreate
                )
            ]
            .align_y(Center)
            .spacing(10),
        ]
        .spacing(12);
        if channels.keys.channel > 0 {
            list = list.push(self.publish_keys());
        }
        if channels.show_create {
            list = list.push(
                container(
                    column![
                        heading("创建公开频道"),
                        hint("只有你能发布消息。订阅者可以阅读全部历史。"),
                        row![
                            input("频道名称", &channels.title, Field::ChannelTitle)
                                .id("channel-title")
                                .on_submit(Action::CreateChannel),
                            iced::widget::button(
                                text(if channels.creating {
                                    "创建中…"
                                } else {
                                    "创建"
                                })
                                .size(14)
                            )
                            .padding([7, 12])
                            .on_press_maybe((!channels.creating).then_some(Action::CreateChannel))
                        ]
                        .spacing(10)
                        .align_y(Center)
                    ]
                    .spacing(10),
                )
                .width(Fill)
                .padding(16)
                .style(|t| panel(surface(t), 12.)),
            );
        } else {
            list = list.push(hint("仅创建者可发布消息，订阅后可阅读全部历史。"));
        }
        for channel in &channels.list {
            list = list.push(self.channel_row(channel));
        }
        if channels.loading {
            list = list.push(hint("正在加载频道…"))
        } else if channels.list.is_empty() {
            list = list.push(hint(if channels.filter.is_empty() {
                "暂无公开频道"
            } else {
                "未找到匹配的频道"
            }))
        } else if channels.next > 0 {
            list = list.push(link("加载更多", Action::Browse(true)));
        }
        list.into()
    }

    pub fn browse_channels(&mut self, more: bool) {
        let hub = &mut self.channels;
        if hub.loading {
            return;
        }
        let params = if more && hub.next > 0 {
            json!({"query":hub.filter,"before":hub.next})
        } else {
            if hub.query.len() > 256 {
                self.info = "频道关键词不能超过 256 字节".into();
                return;
            }
            json!({"query":hub.query})
        };
        self.info.clear();
        self.channels.loading = self.submit(Command::Call("list_channels", params));
    }

    pub fn refresh_channel(&mut self, id: i64) -> bool {
        self.channels.list.iter().any(|c| c.conversation == id)
            && self.submit(Command::Call("list_channels", ChannelLookup(id).params()))
    }

    pub fn receive_channels(&mut self, params: &Value, result: Value) {
        if ChannelLookup::from_params(params).is_none() {
            self.channels.loading = false;
        }
        if let Err(reason) = self.channels.accept(params, result) {
            self.info = reason
        }
    }

    fn publish_keys(&self) -> Ui<'_> {
        let keys = &self.channels.keys;
        let id = keys.channel;
        let mut card = column![
            row![
                heading(format!("频道 #{id} · 发布 API")),
                space().width(Fill),
                link("关闭", Action::ManageKeys(0))
            ]
            .align_y(Center)
        ]
        .spacing(10);
        if let Some(url) = chat_ui_media::preferences::publish_url(&self.account.server, id) {
            card = card.push(link("复制发布地址", Action::Copy(url)));
        }
        if keys.secret.is_some() {
            card = card
                .push(hint("密钥仅可复制一次，关闭后无法再查看。"))
                .push(btn("复制新密钥", Action::CopyPublishKey));
        } else {
            let name = keys.name.trim();
            card = card.push(
                row![
                    input("密钥名称", &keys.name, Field::KeyName),
                    iced::widget::button("创建密钥").on_press_maybe(
                        (!name.is_empty() && name.len() <= 128).then(|| Action::Call(
                            "create_publish_key",
                            json!({"conversation":id,"name":name})
                        ))
                    )
                ]
                .spacing(8),
            );
        }
        for item in &keys.items {
            let when = if number(&item["last_used_at"]) > 0 {
                date(&item["last_used_at"], "%Y-%m-%d %H:%M")
            } else {
                "尚未使用".into()
            };
            let label = string(&item["name"]);
            card = card.push(
                row![
                    text(format!("{label} · {when}")).width(Fill),
                    link(
                        "撤销",
                        Action::Confirm(
                            "撤销此密钥？使用它的程序将无法继续发布。",
                            "revoke_publish_key",
                            json!({"conversation":id,"key_id":item["key_id"]})
                        )
                    )
                ]
                .align_y(Center),
            );
        }
        container(card)
            .width(Fill)
            .padding(14)
            .style(|t| panel(surface(t), 12.))
            .into()
    }

    fn channel_row(&self, channel: &Channel) -> Ui<'static> {
        let id = channel.conversation;
        let owner = if channel.owner_username.is_empty() {
            format!("用户 {}", channel.owner)
        } else {
            format!("@{}", channel.owner_username)
        };
        let status = if channel.owner == self.user {
            "我创建的 · "
        } else if channel.subscribed {
            "已订阅 · "
        } else {
            ""
        };
        let action = if channel.subscribed {
            link("打开", Action::Open(id, None))
        } else {
            btn(
                "订阅并打开",
                Action::Call("subscribe_channel", json!({"conversation":id})),
            )
        };
        container(
            row![
                self.initial_avatar(
                    &channel.title,
                    Some(id),
                    self.skin().metrics.chat.title_icon
                ),
                column![
                    text(clip(&channel.title, 20)).size(16).font(BOLD),
                    hint(format!(
                        "{status}{owner} · @channel_{id} · {} 位订阅者",
                        channel.subscriber_count
                    ))
                ]
                .spacing(4)
                .width(Fill),
                link("分享", Action::Copy(format!("@channel_{id}"))),
                if channel.owner == self.user {
                    row![link("发布 API", Action::ManageKeys(id)), action].spacing(6)
                } else {
                    row![action]
                },
            ]
            .spacing(12)
            .align_y(Center),
        )
        .width(Fill)
        .padding(14)
        .style(|t| panel(surface(t), 12.))
        .into()
    }

    pub fn channel_confirmation(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<(String, &'static str)> {
        if !matches!(method, "delete_channel" | "unsubscribe_channel") {
            return None;
        }
        let id = number(&params["conversation"]);
        let channel = find(&self.data.conversations, id);
        let title = format!("「{}」 #{id}", clip(name(channel), 28));
        match method {
            "delete_channel" => Some((
                format!("删除{title}？所有订阅者都将失去访问权限，全部历史消息无法恢复。"),
                "删除频道",
            )),
            "unsubscribe_channel" => Some((
                format!("退订{title}？你将不再收到消息，可随时重新订阅。"),
                "退订",
            )),
            _ => None,
        }
    }

    pub fn channel_details(&self) -> Ui<'_> {
        let id = self.timeline.id;
        let owner = self.access(id) == Access::ChannelOwner;
        let action = if owner {
            danger("删除频道", "delete_channel", json!({"conversation":id}))
        } else {
            link("退订", unsubscribe(id))
        };
        column![
            heading(format!("{}  #{id}", name(self.conversation()))),
            hint(if owner {
                "你是频道创建者。删除后，所有订阅者都将失去访问权限。"
            } else {
                "频道仅允许创建者发布消息。退订后可以重新订阅。"
            }),
            row![
                link("发现频道", Action::Show(Page::Channels)),
                space::horizontal(),
                action
            ]
            .align_y(Center)
        ]
        .spacing(12)
        .into()
    }

    pub fn read_only(&self) -> Ui<'_> {
        let id = self.timeline.id;
        if self.access(id) != Access::Subscriber {
            return container(hint("此会话仅可浏览历史消息"))
                .padding(14)
                .center_x(Fill)
                .into();
        }
        container(hint("已订阅 · 仅频道创建者可以发布消息"))
            .padding([8, 16])
            .center_x(Fill)
            .into()
    }

    pub fn permits(&self, action: &Action) -> bool {
        use files::FileAction;
        use media::MediaAction;
        let room = self.timeline.id;
        match action {
            Action::Unpin {
                room: target,
                message,
            } => {
                *target == room
                    && self.can_manage_group()
                    && self.conversation()["pinned_message"]["id"] == *message
            }
            Action::Call("pin_group_message", p) => {
                p["conversation"] == room && self.can_manage_group()
            }
            Action::Post(p) if p["poll_options"].is_array() => {
                p["conversation"] == room && self.can_publish_poll()
            }
            Action::Post(p) => self.may_send(number(&p["conversation"])),
            Action::Retry(id) => self
                .pending
                .iter()
                .any(|job| job.id == *id && self.can_retry_pending(job)),
            Action::Remove(id) => self
                .pending
                .iter()
                .any(|job| job.id == *id && job.removable()),
            Action::Files(FileAction::Resume(id)) => self
                .files
                .uploads
                .iter()
                .any(|job| job.id == *id && self.can_post_to(job.conversation)),
            Action::Files(FileAction::Pick | FileAction::Paste(_) | FileAction::Drop(_)) => {
                self.may_send(room)
            }
            Action::Media(MediaAction::Record | MediaAction::Submit) | Action::StartCapture => {
                self.can_post_to(room)
            }
            Action::Files(FileAction::Confirm) | Action::Send => self.may_send(room),
            Action::Edit(_)
            | Action::InsertEmoji(_)
            | Action::Compose(_)
            | Action::Reply(_)
            | Action::Format => {
                self.access(room).writable()
                    && self.posting(self.conversation()) != chat_client::Posting::Blocked
            }
            Action::Show(Page::Poll) => {
                self.can_post_to(room)
                    && matches!(self.access(room), Access::Group | Access::ChannelOwner)
            }
            Action::MentionEveryone => self.can_mention_all(),
            Action::MentionAll => {
                self.can_mention_all()
                    || (self.access(room) == Access::Group
                        && self
                            .drafts
                            .get(&room)
                            .is_some_and(|draft| draft.mention_all))
            }
            Action::StartMention | Action::Mention(_) => self.access(room) == Access::Group,
            Action::Call(
                "edit_message" | "delete_message" | "set_message_reaction" | "close_poll",
                p,
            ) => self.access(number(&p["conversation"])).writable(),
            _ => true,
        }
    }
}

fn unsubscribe(id: i64) -> Action {
    Action::Confirm(
        "退订此频道",
        "unsubscribe_channel",
        json!({"conversation":id}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use files::FileAction;
    use media::MediaAction;

    #[test]
    fn blocked_and_muted_rooms_cannot_receive_posts_or_forwards() {
        let mut app = App {
            connected: true,
            ..Default::default()
        };
        app.data.conversations = vec![
            json!({"id":1,"kind":"direct","user":7}),
            json!({"id":2,"kind":"group","speech_until":-1}),
            json!({"id":3,"kind":"group","group_muted":true}),
            json!({"id":4,"kind":"group","group_muted":true,"speech_role":1}),
        ];
        app.data.blocks.push(json!({"id":7}));
        for room in 1..=3 {
            app.timeline.id = room;
            assert!(!app.permits(&Action::Send));
            assert!(!app.permits(&Action::Media(MediaAction::Record)));
            assert!(!app.permits(&Action::Files(FileAction::Confirm)));
            assert!(!app.permits(&Action::Post(json!({"conversation":room,"forward":12}))));
        }
        app.timeline.id = 4;
        assert!(app.permits(&Action::Send));
        app.timeline.id = 1;
        app.data.blocks.clear();
        assert!(app.permits(&Action::Send));
    }

    #[test]
    fn subscriber_can_read_forward_out_and_vote_but_cannot_compose() {
        let mut app = App {
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 7;
        app.data.conversations = vec![
            json!({"id":7,"kind":"channel","speech_role":0}),
            json!({"id":8,"kind":"channel","speech_role":2}),
            json!({"id":9,"kind":"direct"}),
        ];
        for action in [
            Action::Send,
            Action::Reply(41),
            Action::InsertEmoji("😀"),
            Action::Compose("草稿".into()),
            Action::StartCapture,
            Action::Files(FileAction::Paste(true)),
            Action::Files(FileAction::Drop("image.png".into())),
            Action::Files(FileAction::Pick),
            Action::Media(MediaAction::Record),
            Action::Show(Page::Poll),
            Action::Post(json!({"conversation":7,"forward":12})),
        ] {
            assert!(!app.permits(&action), "{action:?}");
            let _ = app.update(action);
        }
        assert!(app.drafts.is_empty() && !app.files.staging());
        assert_eq!(app.page, Page::Chat);
        for action in [
            Action::Search(true),
            Action::Copy("公告".into()),
            Action::Files(FileAction::Download(41, None)),
            Action::Media(MediaAction::Play(41)),
            Action::Post(json!({"conversation":9,"forward":41})),
            Action::Post(json!({"conversation":8,"forward":41})),
            Action::Call(
                "vote_poll",
                json!({"conversation":7,"message":20,"choices":1}),
            ),
        ] {
            assert!(app.permits(&action), "{action:?}")
        }
        app.timeline.id = 8;
        let _ = app.update(Action::Compose("发布内容".into()));
        assert_eq!(app.drafts[&8].text, "发布内容");
        assert!(app.permits(&Action::Show(Page::Poll)));
        assert!(!app.permits(&Action::MentionAll));
    }

    #[test]
    fn escape_collapses_creation_before_leaving_and_confirmation_identifies_the_channel() {
        let mut app = App {
            page: Page::Channels,
            ..App::default()
        };
        let _ = app.update(Action::ToggleCreate);
        let _ = app.update(Action::Input(Field::ChannelTitle, "公告".into()));
        let _ = app.update(Action::Escape);
        assert!(!app.channels.show_create);
        assert_eq!(app.page, Page::Channels);
        assert_eq!(app.channels.title, "公告");

        app.data.conversations = vec![json!({"id":8,"kind":"channel","username":"公告"})];
        let (prompt, verb) = app
            .channel_confirmation("delete_channel", &json!({"conversation":8}))
            .unwrap();
        assert_eq!(verb, "删除频道");
        assert!(prompt.contains("「公告」 #8") && prompt.contains("无法恢复"));
    }

    #[test]
    fn updating_one_channel_keeps_the_search_and_other_pages() {
        let mut channels = Channels::default();
        let page = |id, count, next| {
            json!({"channels":[{
            "conversation":id,"owner":12,"subscribed":true,
            "title":"公告","subscriber_count":count}],"next":next})
        };
        channels
            .accept(&json!({"query":"公告"}), page(7, 3, 7))
            .unwrap();
        channels
            .accept(&json!({"query":"公告","before":7}), page(5, 1, 5))
            .unwrap();
        channels
            .accept(&ChannelLookup(5).params(), page(5, 2, 0))
            .unwrap();
        assert_eq!(channels.list[1].subscriber_count, 2);
        channels
            .accept(&ChannelLookup(5).params(), page(4, 3, 0))
            .unwrap();
        assert_eq!(channels.list.len(), 1);
        assert_eq!(channels.list[0].conversation, 7);
        assert_eq!(channels.filter, "公告");
        assert_eq!(channels.next, 5);
    }

    #[test]
    fn search_pagination_keeps_original_filter_and_ignores_old_cursor() {
        let mut channels = Channels::default();
        let page = |id, next| {
            json!({"channels":[{"conversation":id,"owner":12,"subscribed":false,
            "title":"开发日志","subscriber_count":3}],"next":next})
        };
        channels
            .accept(&json!({"query":"日志"}), page(3, 3))
            .unwrap();
        channels
            .accept(&json!({"query":"旧搜索","before":3}), page(2, 2))
            .unwrap();
        channels
            .accept(&json!({"query":"日志","before":3}), page(1, 0))
            .unwrap();
        assert_eq!(
            channels
                .list
                .iter()
                .map(|c| c.conversation)
                .collect::<Vec<_>>(),
            [3, 1]
        );
        assert_eq!(channels.next, 0);
    }
}
