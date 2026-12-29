use super::*;
use chat_client::MessageRevision;
use chat_ui_media::thumbnails::{Status, Thumbnail, Thumbnails, nearby};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

type Loaded = (i64, Result<Arc<Thumbnail>, Status>);

/// 聊天中直接显示的图片。
pub(super) struct Pictures {
    cache: Thumbnails<Arc<Thumbnail>>,
    results: (UnboundedSender<Loaded>, UnboundedReceiver<Loaded>),
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            cache: Thumbnails::default(),
            results: unbounded_channel(),
        }
    }
}

impl Pictures {
    /// 断线后丢弃进行中的下载，重新连接时再试。
    pub(super) fn disconnected(&mut self) {
        self.cache.restart();
        self.results = unbounded_channel();
    }

    pub(super) fn forget(&mut self, message: i64) {
        self.cache.forget(message);
    }
}

/// 界面框架各自的图片对象，每张图片只转换一次。
pub struct NativePictures<T>(HashMap<i64, T>);

impl<T> Default for NativePictures<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> NativePictures<T> {
    /// 与当前会话保持一致。`make` 接收宽、高和 RGBA 像素，返回值是不再使用的对象。
    pub fn sync(&mut self, chat: &Chat, mut make: impl FnMut(u32, u32, &[u8]) -> T) -> Vec<T> {
        let shown: HashMap<i64, _> = chat
            .state
            .messages
            .iter()
            .filter(|m| m.picture == Some(Status::Ready))
            .filter_map(|m| Some((m.id, chat.thumbnail(m.id)?)))
            .collect();
        let unused = self.0.extract_if(|id, _| !shown.contains_key(id));
        let unused = unused.map(|(_, picture)| picture).collect();
        for (id, image) in shown {
            self.0.entry(id).or_insert_with(|| {
                let pixels = image.pixels();
                make(pixels.width(), pixels.height(), pixels.as_raw())
            });
        }
        unused
    }

    pub fn get(&self, message: i64) -> Option<&T> {
        self.0.get(&message)
    }
}

impl Chat {
    /// 已加载的消息图片。`Message::picture` 变为就绪后可用。
    pub fn thumbnail(&self, message: i64) -> Option<&Arc<Thumbnail>> {
        self.pictures.cache.get(message)
    }

    pub(super) fn poll_pictures(&mut self) -> bool {
        while let Ok((message, image)) = self.pictures.results.1.try_recv() {
            self.pictures.cache.finish(message, image);
        }
        if self.state.online {
            self.load_nearby_pictures();
        }
        let mut changed = false;
        for row in &mut self.state.messages {
            if let Some(current) = row.picture.filter(|s| *s != Status::Large) {
                let status = self.pictures.cache.status(row.id);
                changed |= current != status;
                row.picture = Some(status);
            }
        }
        changed
    }

    fn load_nearby_pictures(&mut self) {
        let rows = &self.state.messages;
        let wanted = nearby(rows.len(), self.top_visible())
            .map(|i| &rows[i])
            .filter(|row| row.picture.is_some_and(|s| s != Status::Large))
            .map(|row| row.id);
        let Some(files) = self.session.as_ref().map(|s| s.pictures.clone()) else {
            return;
        };
        let room = self.state.active;
        for message in self.pictures.cache.start(wanted) {
            let results = self.pictures.results.0.clone();
            let files = files.clone();
            let started = self.spawn_transfer(async move |transfer| {
                tokio::select! {
                    biased;
                    _ = results.closed() => {}
                    image = Thumbnail::load(&transfer, &files, room, message) => {
                        let _ = results.send((message, image.map(Arc::new)));
                    }
                }
            });
            if started.is_err() {
                self.pictures.cache.finish(message, Err(Status::Failed));
            }
        }
    }

    pub(super) fn clear_picture_files(&mut self) {
        let Some(session) = &self.session else {
            return;
        };
        if session.pictures.clear().is_ok() {
            self.close_tools();
            self.state.notice = "已清除图片缓存".into();
        } else {
            self.tool_error("无法清除图片缓存");
        }
    }

    pub(super) fn open_picture(&mut self, message: i64) -> bool {
        let rows = &self.state.messages;
        let picture = rows
            .iter()
            .find(|m| m.id == message && m.revision != MessageRevision::Deleted)
            .and_then(|m| m.picture);
        match picture {
            None => false,
            Some(Status::Failed) => {
                self.pictures.cache.forget(message);
                true
            }
            Some(_) => {
                self.stop_typing();
                self.save_drafts(true);
                self.view_picture(message);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(id: i64, size: u64) -> Value {
        json!({"id":id,"conversation":7,"from":2,"content":"message","caption":"海边",
            "attachment":{"filename":"a.png","media_type":"image/png","size":size}})
    }

    fn room() -> Chat {
        let mut chat = Chat::default();
        chat.event(Event::Online(1));
        chat.set_active(7);
        chat
    }

    #[test]
    fn a_picture_shows_its_caption_and_keeps_its_name_for_quotes() {
        let mut chat = room();
        chat.incoming(&picture(3, 100));
        chat.incoming(&picture(4, 9 * 1024 * 1024));
        let rows = &chat.state.messages;
        assert_eq!(rows[0].body, "海边");
        assert_eq!(rows[0].summary(), "[附件] a.png 海边");
        assert_eq!(rows[0].picture, Some(Status::Loading));
        assert_eq!(rows[1].picture, Some(Status::Large));
        let view = serde_json::to_value(&rows[1]).unwrap();
        assert_eq!(view["picture"], "图片较大，点按查看");

        let mut retracted = picture(3, 100);
        retracted["deleted"] = true.into();
        chat.event(Event::Notification("message_updated".into(), retracted));
        assert_eq!(chat.state.messages[0].picture, None);
        assert_eq!(chat.state.messages[0].body, "消息已撤回");
    }

    #[test]
    fn saved_pictures_follow_retractions_and_can_be_cleared() {
        let root = tempfile::tempdir().unwrap();
        let (commands, _receiver) = tokio::sync::mpsc::channel(8);
        let mut chat = room();
        chat.session = Some(Session::new(
            Client::from_parts(commands, root.path().join("account")),
            ReceiverStream::new(tokio::sync::mpsc::channel(1).1),
        ));
        let dir = root.path().join("account/pictures/9");
        std::fs::create_dir_all(&dir).unwrap();
        for id in [3, 4] {
            std::fs::write(dir.join(format!("{id}.png")), b"png").unwrap();
        }
        chat.event(Event::Notification(
            "message_updated".into(),
            json!({"conversation":9,"id":3,"deleted":true}),
        ));
        assert!(!dir.join("3.png").exists() && dir.join("4.png").exists());
        chat.clear_picture_files();
        assert!(!dir.exists());
        assert_eq!(chat.state.notice, "已清除图片缓存");
    }

    #[test]
    fn a_loaded_picture_becomes_ready_and_a_failed_one_can_be_retried() {
        let mut chat = room();
        chat.incoming(&picture(3, 100));
        chat.incoming(&picture(4, 100));
        chat.incoming(&picture(5, 100));
        chat.state.online = false;
        assert_eq!(chat.pictures.cache.start(3..6), [3, 4, 5]);
        let image = image::RgbaImage::new(8, 8);
        let sender = chat.pictures.results.0.clone();
        let image = Arc::new(Thumbnail::new(image.into()));
        sender.send((3, Ok(image))).unwrap();
        sender.send((4, Err(Status::Failed))).unwrap();
        sender.send((5, Err(Status::Unreadable))).unwrap();
        assert!(chat.poll_pictures());
        assert!(!chat.poll_pictures(), "没有变化时不重绘");
        assert_eq!(chat.state.messages[0].picture, Some(Status::Ready));
        assert!(chat.thumbnail(3).is_some());
        let mut native = NativePictures::default();
        assert!(native.sync(&chat, |w, h, _| (w, h)).is_empty());
        assert_eq!(native.get(3), Some(&(480, 360)));
        assert_eq!(native.get(4), None);
        assert_eq!(chat.state.messages[1].picture, Some(Status::Failed));
        assert!(chat.open_picture(4));
        chat.poll_pictures();
        assert_eq!(chat.state.messages[1].picture, Some(Status::Loading));
        assert!(chat.open_picture(5));
        chat.poll_pictures();
        assert_eq!(chat.state.messages[2].picture, Some(Status::Unreadable));
        assert!(!chat.open_picture(9));
    }
}
