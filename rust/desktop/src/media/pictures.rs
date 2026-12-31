use super::*;
use chat_ui_media::thumbnails::{self, Status, Thumbnail};
use iced::Fill;

impl App {
    fn picture_status(&self, message: &Value) -> Option<Status> {
        let status = thumbnails::picture(message)?;
        if status == Status::Large {
            return Some(status);
        }
        Some(self.media.pictures.status(number(&message["id"])))
    }

    pub(crate) fn load_pictures(&mut self) -> Task<Action> {
        let (Some(session), Some(files)) = (&self.media.session, &self.media.files) else {
            return Task::none();
        };
        let rows = &self.timeline.messages;
        let top = self.timeline.top.and_then(|top| {
            rows.binary_search_by_key(&top.id, |m| number(&m["id"]))
                .ok()
        });
        let wanted = thumbnails::nearby(rows.len(), top)
            .map(|i| &rows[i])
            .filter(|m| thumbnails::picture(m) == Some(Status::Loading))
            .map(|m| number(&m["id"]));
        let id = session.id;
        let room = self.timeline.id;
        Task::batch(
            self.media
                .pictures
                .start(wanted)
                .into_iter()
                .map(|message| {
                    let transfer = session.transfer.clone();
                    let files = files.clone();
                    Task::perform(
                        async move { Thumbnail::load(&transfer, &files, room, message).await },
                        move |image| {
                            let image = image.map(|image| {
                                let pixels = image.into_pixels();
                                Handle::from_rgba(
                                    pixels.width(),
                                    pixels.height(),
                                    pixels.into_raw(),
                                )
                            });
                            Action::Media(MediaAction::Loaded(id, message, image))
                        },
                    )
                }),
        )
    }

    /// 消息中的图片，没有图片时为空。
    pub(crate) fn picture(&self, message: &Value, channel: bool) -> Option<Ui<'_>> {
        let status = self.picture_status(message)?;
        let id = number(&message["id"]);
        let content: Ui<'_> = match self.media.pictures.get(id) {
            Some(handle) => iced::widget::image(handle.clone())
                .width(Fill)
                .height(Fill)
                .into(),
            None => iced::widget::container(view::hint(status.hint()))
                .center(Fill)
                .into(),
        };
        let [width, height] = thumbnails::SIZE.map(f32::from);
        let frame = iced::widget::container(content)
            .width(if channel {
                Fill
            } else {
                iced::Length::Fixed(width)
            })
            .height(height)
            .style(|theme| {
                iced::widget::container::background(appearance::rgb(
                    appearance::skin(theme).colors.subtle,
                ))
            });
        let picking = !self.timeline.selection.is_empty()
            || self.modifiers.command()
            || self.modifiers.shift();
        let press = if picking {
            Action::ToggleSelection(id)
        } else if status == Status::Failed {
            Action::Media(MediaAction::Reload(id))
        } else {
            Action::Files(files::FileAction::Preview(id, None))
        };
        Some(
            iced::widget::mouse_area(frame)
                .on_press(press)
                .interaction(iced::mouse::Interaction::Pointer)
                .into(),
        )
    }
}
