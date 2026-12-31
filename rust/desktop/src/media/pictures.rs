use super::*;
use chat_ui_media::thumbnails::{self, Status, Thumbnail};

impl App {
    pub(crate) fn thumbnail(&self, message: i64) -> Option<Handle> {
        self.media.pictures.get(message).cloned()
    }

    pub(crate) fn picture_status(&self, message: &Value) -> Option<Status> {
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
}
