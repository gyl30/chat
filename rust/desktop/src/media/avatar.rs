use super::*;
use chat_client::media::Avatar;
pub(super) use chat_ui_media::avatar::edit;
#[cfg(test)]
use chat_ui_media::avatar::prepare;
use chat_ui_media::avatar::thumbnail;
use iced::widget::{container, image, row, text};
type Picture = ::image::RgbaImage;
const SIDE: u32 = 96;

struct Icon {
    original: Picture,
    shown: image::Handle,
}

impl Icon {
    fn new(original: Picture, percent: u8) -> Self {
        let mut shown = original.clone();
        round_corners(&mut shown, percent);
        Self {
            shown: image::Handle::from_rgba(SIDE, SIDE, shown.into_raw()),
            original,
        }
    }
}

/// 软件渲染不支持图片圆角，因此直接改图片四角的透明度。
fn round_corners(picture: &mut Picture, percent: u8) {
    let side = SIDE as f32;
    let radius = side * f32::from(percent.min(50)) / 100.;
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let outside = |at: u32| {
            let at = at as f32 + 0.5;
            (radius - at).max(at - (side - radius)).max(0.)
        };
        let distance = outside(x).hypot(outside(y));
        let coverage = (radius - distance + 0.5).clamp(0., 1.);
        if radius > 0. {
            pixel[3] = (f32::from(pixel[3]) * coverage).round() as u8;
        }
    }
}

#[derive(Default)]
pub(super) struct Avatars {
    icons: HashMap<Avatar, (i64, Option<Icon>)>,
    percent: u8,
    pub editing: bool,
}

impl Avatars {
    /// 断线后保留已取得的头像，其余的重新读取。
    pub fn restart(&mut self) {
        self.icons.retain(|_, (_, icon)| icon.is_some());
        self.editing = false;
    }

    /// 换主题后按新的圆角比例重新裁剪。
    pub fn reshape(&mut self, percent: u8) {
        if self.percent == percent {
            return;
        }
        self.percent = percent;
        for (_, icon) in self.icons.values_mut() {
            if let Some(old) = icon.take() {
                *icon = Some(Icon::new(old.original, percent));
            }
        }
    }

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
                    Ok::<_, String>(thumbnail(&picture.data, SIDE)?.into_rgba8())
                })
                .await
                .ok()?
                .ok()?;
                Some((picture.revision, Some(icon)))
            },
            move |result| Action::Media(MediaAction::Fetched(session, key, revision, result)),
        )
    }

    pub fn received(
        &mut self,
        key: Avatar,
        revision: i64,
        picture: Option<(i64, Option<Picture>)>,
    ) {
        if self
            .icons
            .get(&key)
            .is_some_and(|(pending, _)| *pending == revision)
        {
            if let Some((revision, picture)) = picture {
                let icon = picture.map(|picture| Icon::new(picture, self.percent));
                self.icons.insert(key, (revision, icon));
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

    pub(super) fn list(&mut self, rows: &[Value], session: &Session) -> Task<Action> {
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
    pub(crate) fn has_avatar(&self, id: i64, group: bool) -> bool {
        let key = if group {
            Avatar::Group(id)
        } else {
            Avatar::User(id)
        };
        matches!(self.media.avatars.icons.get(&key), Some((_, Some(_))))
    }

    /// 用户的头像图片，还没有取得时为空。
    pub(crate) fn face(&self, user: i64) -> Option<image::Handle> {
        let (_, icon) = self.media.avatars.icons.get(&Avatar::User(user))?;
        Some(icon.as_ref()?.shown.clone())
    }

    /// 读取不在联系人和成员列表里的头像，例如投票人。
    pub(crate) fn load_avatars(&mut self, people: &[Value]) -> Task<Action> {
        match &self.media.session {
            Some(session) => self.media.avatars.list(people, session),
            None => Task::none(),
        }
    }

    pub(crate) fn avatar(&self, name: &str, id: i64, group: bool) -> Ui<'_> {
        self.avatar_sized(name, id, group, self.skin().metrics.chat.title_icon)
    }

    pub(crate) fn avatar_sized(&self, name: &str, id: i64, group: bool, size: u16) -> Ui<'_> {
        let picture = if group {
            Avatar::Group(id)
        } else {
            Avatar::User(id)
        };
        self.portrait(name, Some(picture), group.then_some(id), size, None)
    }

    /// 成员、联系人等列表里的用户头像，首字用中等字重。
    pub(crate) fn list_avatar(&self, name: &str, id: i64, size: u16) -> Ui<'_> {
        let letter = if size > 40 { 19. } else { 17. };
        self.portrait(name, Some(Avatar::User(id)), None, size, Some(letter))
    }

    /// 申请、搜索结果等处的用户头像，底色由用户编号决定。
    pub(crate) fn user_avatar(&self, name: &str, id: i64, size: u16) -> Ui<'_> {
        self.portrait(name, Some(Avatar::User(id)), Some(id), size, None)
    }

    /// 没有图片时显示首字，底色由 `key` 决定，没有编号时由名称决定。
    pub(crate) fn portrait(
        &self,
        name: &str,
        picture: Option<Avatar>,
        key: Option<i64>,
        size: u16,
        letter: Option<f32>,
    ) -> Ui<'_> {
        let icon = picture.and_then(|picture| self.media.avatars.icons.get(&picture));
        let Some((_, Some(icon))) = icon else {
            return self.lettered(name, key, size, letter);
        };
        let border = self.avatar_border(size);
        let edge = f32::from(size);
        container(image(icon.shown.clone()).width(edge).height(edge))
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
        self.lettered(name, group, size, None)
    }

    fn lettered(
        &self,
        name: &str,
        key: Option<i64>,
        size: u16,
        letter: Option<f32>,
    ) -> Ui<'static> {
        let skin = self.skin();
        let background = skin.avatars[chat_theme::avatar_index(name, key)];
        let border = self.avatar_border(size);
        // 列表之外的头像在 Qt 中先画成图标，首字是粗体。
        let font = if letter.is_some() {
            self.kit().semibold_font()
        } else {
            crate::appearance::font(skin, 700)
        };
        container(
            text(chat_theme::initial(name))
                .size(letter.unwrap_or((f32::from(size) * 9. / 22.).floor()))
                .color(view::rgb(skin.colors.avatar_text))
                .font(font),
        )
        .center(f32::from(size))
        .style(move |_| container::background(view::rgb(background)).border(border))
        .into()
    }

    pub(crate) fn avatar_tools(&self) -> Ui<'_> {
        let image = self.avatar(&self.account.username, self.user, false);
        if self.media.avatars.editing {
            return row![image, view::hint("正在更新头像…")]
                .align_y(iced::Center)
                .spacing(6)
                .into();
        }
        row![
            image,
            view::link("更换头像", Action::Media(MediaAction::Choose(None))),
            view::danger("清除头像", "clear_avatar", json!({}))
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
    fn rounding_clears_the_corners_and_keeps_the_middle() {
        let full = Picture::from_pixel(SIDE, SIDE, ::image::Rgba([10, 20, 30, 255]));
        let mut round = full.clone();
        round_corners(&mut round, 50);
        assert_eq!(round.get_pixel(0, 0)[3], 0);
        assert!(round.get_pixel(SIDE / 2, 0)[3] > 250);
        assert_eq!(round.get_pixel(SIDE / 2, SIDE / 2)[3], 255);
        let mut square = full.clone();
        round_corners(&mut square, 0);
        assert_eq!(square, full);
    }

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
