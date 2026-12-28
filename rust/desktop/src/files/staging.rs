use super::*;
use crate::view::{btn, input};
use chat_ui_media::clipboard::{MAX_PICTURES, Picture};
use iced::widget::column;
use iced::{
    Fill,
    widget::{image, scrollable},
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub path: PathBuf,
    pub temporary: Option<Arc<tempfile::TempDir>>,
    preview: Option<image::Handle>,
}

impl Item {
    pub fn path(path: PathBuf) -> Self {
        Self {
            path,
            temporary: None,
            preview: None,
        }
    }

    pub fn picture(image: ::image::RgbaImage) -> Result<Self, String> {
        Ok(Self::staged(Picture::stage(image, (260, 140))?))
    }

    fn staged(picture: Picture) -> Self {
        let tiny = picture.preview;
        let preview = image::Handle::from_rgba(tiny.width(), tiny.height(), tiny.into_raw());
        Self {
            path: picture.path,
            temporary: Some(Arc::new(picture.directory)),
            preview: Some(preview),
        }
    }
}

pub(super) fn clipboard() -> Result<Item, String> {
    Picture::paste((260, 140)).map(Item::staged)
}

impl Files {
    pub(crate) fn switch_staging(&mut self, from: i64, to: i64) {
        if from == to {
            return;
        }
        if from > 0 && self.staging() {
            self.parked.insert(
                from,
                (
                    std::mem::take(&mut self.staged),
                    std::mem::take(&mut self.caption),
                ),
            );
        }
        (self.staged, self.caption) = self.parked.remove(&to).unwrap_or_default();
    }

    pub(crate) fn forget_staging(&mut self, room: i64) {
        self.parked.remove(&room);
    }

    pub(crate) fn retain_staging(&mut self, rooms: &[Value]) {
        self.parked.retain(|id, _| !find(rooms, *id).is_null());
    }

    // 异步准备期间可能已经切换会话或修改暂存列表，只移除提交的条目。
    pub(super) fn finish_staging(&mut self, active: i64, room: i64, jobs: &[(Upload, Item)]) {
        let pending = if active == room {
            &mut self.staged
        } else if let Some((items, _)) = self.parked.get_mut(&room) {
            items
        } else {
            return;
        };
        pending.retain(|item| !jobs.iter().any(|(_, sent)| item.path == sent.path));
        if pending.is_empty() {
            if active == room {
                self.caption.clear();
            } else {
                self.forget_staging(room);
            }
        }
    }

    pub(crate) fn pictures_only(&self) -> bool {
        self.staging()
            && self.caption.is_empty()
            && self.staged.iter().all(|i| i.temporary.is_some())
    }

    pub(super) fn caption_index(&self) -> usize {
        if self.staged.iter().all(|i| i.temporary.is_some()) {
            self.staged.len().saturating_sub(1)
        } else {
            0
        }
    }

    pub(crate) fn clear_staging(&mut self) {
        self.staged.clear();
        self.caption.clear();
    }

    pub(crate) fn staging(&self) -> bool {
        !self.staged.is_empty()
    }

    pub(super) fn add(&mut self, item: Item) -> Result<(), String> {
        if item.temporary.is_some()
            && self.staged.iter().filter(|i| i.temporary.is_some()).count() >= MAX_PICTURES
        {
            return Err(format!("每个会话最多暂存 {MAX_PICTURES} 张图片"));
        }
        if self.staged.len() >= 20 {
            return Err("一次最多选择 20 个文件".into());
        }
        if !self.staged.iter().any(|i| i.path == item.path) {
            self.staged.push(item)
        }
        Ok(())
    }

    pub(crate) fn preview(&self, draft: &Draft) -> Ui<'_> {
        let mut contents = column![].spacing(4);
        for (idx, item) in self.staged.iter().enumerate() {
            let mut entry = row![].spacing(10).align_y(Center);
            if let Some(image) = &item.preview {
                entry = entry.push(image::Image::new(image).height(76))
            }
            let name = item.path.file_name().unwrap_or_default().to_string_lossy();
            contents = contents.push(
                entry
                    .push(hint(clip(&name, 42)))
                    .push(space::horizontal())
                    .push(link("移除", Action::Files(FileAction::Unstage(idx)))),
            );
        }
        let list = scrollable(contents).height(100).width(Fill);
        if self.pictures_only() {
            let detail = if !draft.text.trim().is_empty() && draft.picture_caption().is_none() {
                "图片和文字将分开发送"
            } else {
                "输入框里的文字随最后一张图片发送"
            };
            return column![
                list,
                row![
                    hint(detail),
                    space::horizontal(),
                    link("取消", Action::Files(FileAction::Discard))
                ]
                .align_y(Center)
            ]
            .spacing(4)
            .into();
        }
        let label = if self.caption_index() > 0 {
            "最后一张图片说明（可选）"
        } else if self.staged.len() > 1 {
            "首个附件说明（可选）"
        } else {
            "附件说明（可选）"
        };
        let confirm = Action::Files(FileAction::Confirm);
        column![
            list,
            row![
                input(label, &self.caption, Field::Caption).on_submit(confirm.clone()),
                link("取消", Action::Files(FileAction::Discard)),
                btn(format!("发送 {} 项", self.staged.len()), confirm)
            ]
            .align_y(Center)
            .spacing(6)
        ]
        .spacing(8)
        .into()
    }
}

impl App {
    pub(crate) fn stage_image(&mut self, image: ::image::RgbaImage) -> Task<Action> {
        self.prepare_picture(false, move || Item::picture(image))
    }

    pub(super) fn prepare_picture(
        &mut self,
        silent: bool,
        prepare: impl FnOnce() -> Result<Item, String> + Send + 'static,
    ) -> Task<Action> {
        let id = self.timeline.id;
        if self.files.active.is_some() || id == 0 || self.page != Page::Chat {
            return Task::none();
        }
        self.files.start(
            Operation::Picture(id),
            Task::perform(
                async move {
                    let image = tokio::task::spawn_blocking(prepare)
                        .await
                        .map_err(|_| "无法处理图片".to_owned())??;
                    Ok(vec![image])
                },
                move |result| FileAction::Staged(id, silent, result),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_picture_only_consumes_the_confirmed_draft() {
        let mut app = App::default();
        app.timeline.id = 1;
        app.change_draft(Action::Compose("图片说明".into()));
        let sent = app.drafts[&1].clone();
        app.change_draft(Action::Compose("新内容".into()));
        app.change_draft(Action::Compose(sent.text.clone()));
        let newer = app.drafts[&1].clone();
        app.finish_picture_draft(sent);
        assert_eq!(app.drafts[&1], newer);

        app.timeline.id = 2;
        app.change_draft(Action::Compose("另一会话".into()));
        app.unsaved.clear();
        app.finish_picture_draft(newer);
        assert!(app.drafts[&1].text.is_empty());
        assert!(app.unsaved.contains(&1));
        assert_eq!(app.drafts[&2].text, "另一会话");
    }

    #[test]
    fn picture_upload_does_not_send_the_caption_twice() {
        let mut app = App::default();
        app.timeline.id = 1;
        app.change_draft(Action::Compose("说明".into()));
        let _ = app.files.start(Operation::Picture(1), Task::none());
        assert!(app.files.defer_send(1, None));
        assert!(!app.files.defer_send(2, None));
        app.files.active = None;
        app.files.picture_drafts.insert(9, app.drafts[&1].clone());
        assert!(app.files.defer_send(1, app.drafts.get(&1)));
        app.change_draft(Action::Compose("下一条".into()));
        assert!(!app.files.defer_send(1, app.drafts.get(&1)));
        app.files.cancelled(9);
        assert!(app.files.picture_drafts.is_empty());
        assert_eq!(app.drafts[&1].text, "下一条");
    }

    #[test]
    fn generated_image_exists_only_while_staged() {
        let mut files = Files::default();
        let item = Item::picture(::image::RgbaImage::new(64, 32)).unwrap();
        let path = item.path.clone();
        files.add(item).unwrap();
        assert_eq!(::image::image_dimensions(&path).unwrap(), (64, 32));
        files.clear_staging();
        assert!(!path.exists());
    }

    #[test]
    fn picture_drafts_follow_the_room_and_release_removed_files() {
        let mut files = Files::default();
        let picture = || Item::picture(::image::RgbaImage::new(8, 8)).unwrap();
        for _ in 0..MAX_PICTURES {
            files.add(picture()).unwrap();
        }
        assert!(files.add(picture()).is_err());
        assert_eq!(files.caption_index(), MAX_PICTURES - 1);
        files.caption = "原会话".into();
        let first = files.staged[0].path.clone();
        files.switch_staging(1, 2);
        assert!(!files.staging() && files.caption.is_empty());
        files.add(picture()).unwrap();
        let second = files.staged[0].path.clone();
        files.switch_staging(2, 1);
        assert_eq!(files.caption, "原会话");
        assert_eq!(files.staged.len(), MAX_PICTURES);
        files.add(Item::path("file".into())).unwrap();
        assert_eq!(files.caption_index(), 0);
        files.retain_staging(&[json!({"id":1})]);
        assert!(!second.exists() && first.exists());
        files.clear_staging();
        assert!(!first.exists());
    }
}
