use super::*;
use chat_client::media::Avatar;
pub(super) use chat_ui_media::avatar::edit;
#[cfg(test)]
use chat_ui_media::avatar::prepare;
use chat_ui_media::avatar::thumbnail;
use iced::widget::{container, image, row, text};
type Icon = iced::widget::image::Handle;

#[derive(Default)]
pub(super) struct Avatars {
    icons: HashMap<Avatar, (i64, Option<Icon>)>,
    pub editing: bool,
}

impl Avatars {
    pub fn change(
        &mut self,
        key: Avatar,
        revision: i64,
        present: bool,
        media: &Session,
    ) -> Task<Action> {
        if self
            .icons
            .get(&key)
            .is_some_and(|(current, _)| *current >= revision)
        {
            return Task::none();
        }
        self.icons.insert(key, (revision, None));
        if !present {
            return Task::none();
        }
        let session = media.id;
        let transfer = media.transfer.clone();
        let downloads = media.downloads.clone();
        Task::perform(
            async move {
                let _permit = downloads.acquire().await.ok()?;
                let picture = transfer.avatar(key, revision).await.ok()?;
                if picture.data.is_empty() {
                    return Some((picture.revision, None));
                }
                let icon = tokio::task::spawn_blocking(move || {
                    let pixels = thumbnail(&picture.data, 96)?.into_rgba8().into_raw();
                    Ok::<_, String>(Icon::from_rgba(96, 96, pixels))
                })
                .await
                .ok()?
                .ok()?;
                Some((picture.revision, Some(icon)))
            },
            move |result| Action::Media(MediaAction::Fetched(session, key, revision, result)),
        )
    }

    pub fn received(&mut self, key: Avatar, revision: i64, picture: Option<(i64, Option<Icon>)>) {
        if self
            .icons
            .get(&key)
            .is_some_and(|(pending, _)| *pending == revision)
        {
            if let Some(value) = picture {
                self.icons.insert(key, value);
            } else {
                self.icons.remove(&key);
            }
        }
    }

    pub fn events(
        &mut self,
        event: &Event,
        conversations: &[Value],
        session: &Session,
    ) -> Task<Action> {
        match event {
            // 连接之前显示的会话此时才能读取头像。
            Event::Online(user) => Task::batch([
                self.change(Avatar::User(*user), 0, true, session),
                self.list(conversations, session),
            ]),
            Event::Conversations(update) => self.list(&update.conversations, session),
            Event::Notification(method, p) if method == "avatar" => self.change(
                Avatar::User(number(&p["user"])),
                number(&p["avatar_revision"]),
                p["has_avatar"] == true,
                session,
            ),
            Event::Reply { method, result, .. } => {
                let rows = match *method {
                    "get_contacts" | "search_users" | "list_blocked_users" => {
                        items(&result["users"])
                    }
                    "get_friend_requests" => {
                        return Task::batch(
                            items(&result["incoming"])
                                .iter()
                                .chain(items(&result["outgoing"]))
                                .map(|entry| {
                                    let user = &entry["user"];
                                    self.change(
                                        Avatar::User(number(&user["id"])),
                                        number(&user["avatar_revision"]),
                                        user["has_avatar"] == true,
                                        session,
                                    )
                                }),
                        );
                    }
                    "get_members" => items(&result["members"]),
                    _ => return Task::none(),
                };
                self.list(rows, session)
            }
            _ => Task::none(),
        }
    }

    fn list(&mut self, rows: &[Value], session: &Session) -> Task<Action> {
        Task::batch(rows.iter().filter_map(|u| {
            let id = number(&u["id"]);
            let key = match string(&u["kind"]) {
                "channel" => return None,
                "group" => Avatar::Group(id),
                "direct" => Avatar::User(number(&u["user"])),
                _ => Avatar::User(id),
            };
            Some(self.change(
                key,
                u["avatar_revision"].as_i64()?,
                u["has_avatar"] == true,
                session,
            ))
        }))
    }
}

impl App {
    pub(in crate::media) fn target(&self, group: bool) -> Avatar {
        if group {
            Avatar::Group(self.timeline.id)
        } else {
            Avatar::User(self.user)
        }
    }

    pub(crate) fn avatar(&self, name: &str, id: i64, group: bool) -> Ui<'_> {
        self.avatar_sized(name, id, group, self.skin().metrics.chat.title_icon)
    }

    pub(crate) fn avatar_sized(&self, name: &str, id: i64, group: bool, size: u16) -> Ui<'_> {
        let key = if group {
            Avatar::Group(id)
        } else {
            Avatar::User(id)
        };
        let Some((_, Some(icon))) = self.media.avatars.icons.get(&key) else {
            return self.initial_avatar(name, group.then_some(id), size);
        };
        let border = self.avatar_border(size);
        let edge = f32::from(size);
        container(
            image(icon.clone())
                .width(edge)
                .height(edge)
                .border_radius(border.radius),
        )
        .style(move |_| container::Style::default().border(border))
        .into()
    }

    fn avatar_border(&self, size: u16) -> iced::Border {
        let skin = self.skin();
        let radius = &skin.metrics.radius;
        iced::border::rounded(f32::from(size) * f32::from(radius.avatar_percent) / 100.)
            .width(f32::from(radius.avatar_frame))
            .color(view::rgb(skin.colors.avatar_frame))
    }

    pub(crate) fn initial_avatar(&self, name: &str, group: Option<i64>, size: u16) -> Ui<'static> {
        let skin = self.skin();
        let background = skin.avatars[chat_theme::avatar_index(name, group)];
        let border = self.avatar_border(size);
        container(
            text(chat_theme::initial(name))
                .size((f32::from(size) * 0.37).round())
                .color(view::rgb(skin.colors.avatar_text))
                .font(appearance::semibold(&skin.metrics.font)),
        )
        .center(f32::from(size))
        .style(move |_| container::background(view::rgb(background)).border(border))
        .into()
    }

    pub(crate) fn avatar_tools(&self, group: bool) -> Ui<'_> {
        let (name, id, params) = if group {
            (
                name(self.conversation()),
                self.timeline.id,
                json!({"conversation":self.timeline.id}),
            )
        } else {
            (self.account.username.as_str(), self.user, json!({}))
        };
        let image = self.avatar(name, id, group);
        if self.media.avatars.editing {
            return row![image, view::hint("正在更新头像…")]
                .align_y(iced::Center)
                .spacing(6)
                .into();
        }
        row![
            image,
            view::link("更换头像", Action::Media(MediaAction::Choose(group))),
            view::danger("清除头像", "clear_avatar", params)
        ]
        .align_y(iced::Center)
        .spacing(6)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cropped_avatar_is_square_and_preserves_transparency() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("avatar.png");
        let original = ::image::RgbaImage::from_fn(512, 256, |x, _| {
            if (128..384).contains(&x) {
                ::image::Rgba([45, 112, 12, 125])
            } else {
                ::image::Rgba([255; 4])
            }
        });
        original.save(&path).unwrap();
        let png = prepare(&path).unwrap();
        let result = ::image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(result.dimensions(), (256, 256));
        assert!(result.pixels().all(|p| p.0 == [45, 112, 12, 125]));
        assert_eq!(::image::open(&path).unwrap().width(), 512);
        assert!(thumbnail(b"invalid", 96).is_err());
    }
}
