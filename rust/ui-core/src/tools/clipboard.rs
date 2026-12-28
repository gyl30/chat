mod editor;
use super::*;
use chat_client::Upload;
use chat_ui_media::clipboard::{MAX_PICTURES, Picture};
use media::{AfterUpload, PendingFile};
use std::collections::VecDeque;

struct Preview {
    directory: Arc<tempfile::TempDir>,
    path: std::path::PathBuf,
    dimensions: (u32, u32),
    png: Vec<u8>,
}

impl Preview {
    fn new(picture: Picture) -> Result<Self, String> {
        Ok(Self {
            png: picture.preview_png()?,
            directory: Arc::new(picture.directory),
            path: picture.path,
            dimensions: picture.dimensions,
        })
    }
}

#[derive(Clone)]
pub(super) struct Pictures {
    room: i64,
    reply: i64,
    caption: String,
    draft: Option<chat_client::Draft>,
    items: Vec<Arc<Preview>>,
}

pub(super) struct PictureDraft {
    batch: Pictures,
    caption: usize,
}

impl Pictures {
    fn new(room: i64, reply: i64) -> Self {
        Self {
            room,
            reply,
            caption: String::new(),
            draft: None,
            items: vec![],
        }
    }

    fn use_draft(&mut self, chat: &Chat) {
        if self.items.is_empty()
            && self.caption.is_empty()
            && let Some(draft) = chat.drafts.get(self.room)
            && draft.reply_to == self.reply
            && !draft.text.trim().is_empty()
        {
            if let Some(text) = draft.picture_caption() {
                self.caption = text.to_owned();
            }
            self.draft = Some(draft.clone());
        }
    }

    async fn prepare(self) -> Result<VecDeque<PendingFile>, String> {
        let mut jobs = VecDeque::new();
        let text = chat_client::attachment_caption(&self.caption)?;
        let mut source = self.draft.and_then(|draft| match draft.picture_caption() {
            None => Some(AfterUpload::SendText(draft)),
            Some(caption) if Some(caption) == text => Some(AfterUpload::ClearCaption(draft)),
            _ => None,
        });
        let count = self.items.len();
        for (index, image) in self.items.into_iter().enumerate() {
            let last = index + 1 == count;
            let caption = text.filter(|_| last).map(str::to_owned);
            let mut job = Upload::prepare(self.room, self.reply, &image.path, caption).await?;
            job.set_temporary();
            jobs.push_back(PendingFile {
                job,
                after: if last { source.take() } else { None },
                directory: Some(image.directory.clone()),
            });
        }
        Ok(jobs)
    }
}

#[derive(Clone, Copy)]
enum ImageSource {
    Clipboard,
    Screen,
}

impl Chat {
    pub(super) fn copy_text(&mut self, text: &str) {
        if text.is_empty() {
            return self.tool_error("没有可复制的文本");
        }
        match self.clipboard.copy(text) {
            Ok(()) => {
                self.close_tools();
                self.state.notice = "已复制到剪贴板".into();
            }
            Err(reason) => self.tool_error(reason),
        }
    }

    pub(crate) fn park_preview(&mut self) -> bool {
        for page in self.tools.history.iter_mut().rev() {
            if let Some(PictureDraft { mut batch, caption }) = page.preview.take() {
                batch.caption.clone_from(&page.inputs[caption]);
                self.tools.pictures.insert(batch.room, batch);
                return true;
            }
        }
        false
    }

    pub(crate) fn prune_pictures(&mut self) {
        self.tools
            .pictures
            .retain(|id, _| self.state.rooms.iter().any(|r| r.id == *id));
    }

    pub(super) fn picture_controls(&self, p: &mut Page, room: i64, reply: i64, caption: usize) {
        if let Some(saved) = self.tools.pictures.get(&room) {
            p.button(
                format!("继续编辑 {} 张暂存图片", saved.items.len()),
                "保留原回复对象和说明",
                move |c, _| {
                    if room != c.state.active || !c.state.writable {
                        return c.tool_error("当前无法发言");
                    }
                    if let Some(batch) = c.tools.pictures.remove(&room) {
                        c.preview_pictures(batch, true);
                    }
                },
            );
        } else {
            Pictures::new(room, reply).add_controls(p, caption);
        }
    }

    pub(crate) fn capture_screen(&mut self) -> bool {
        self.picture_shortcut(ImageSource::Screen)
    }

    pub(crate) fn paste_picture(&mut self) -> bool {
        self.picture_shortcut(ImageSource::Clipboard)
    }

    fn picture_shortcut(&mut self, source: ImageSource) -> bool {
        let room = self.state.active;
        if !self.state.online || !self.state.writable || room <= 0 || !self.tools.history.is_empty()
        {
            return false;
        }
        let reply = self.drafts.get(room).map_or(0, |draft| draft.reply_to);
        let mut batch = self
            .tools
            .pictures
            .get(&room)
            .cloned()
            .unwrap_or_else(|| Pictures::new(room, reply));
        batch.use_draft(self);
        self.send_media(batch.reply);
        self.stage_picture(batch, source);
        true
    }

    fn stage_picture(&mut self, mut batch: Pictures, source: ImageSource) {
        if batch.room != self.state.active || !self.state.writable {
            return self.tool_error("当前无法发言");
        }
        if batch.items.len() >= MAX_PICTURES {
            return self.tool_error("已达到暂存图片上限");
        }
        self.media_task(
            false,
            move |_| async move {
                let bounds = (480, 320);
                let picture = match source {
                    ImageSource::Clipboard => Picture::paste(bounds)?,
                    ImageSource::Screen => {
                        // 给用户切换窗口的时间。返回上页会取消等待，截图不会直接发出。
                        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                        let Some(image) = chat_ui_media::screen::grab()
                            .await
                            .map_err(|_| "无法截图，请检查系统权限")?
                        else {
                            return Ok(None);
                        };
                        Picture::stage(image, bounds)?
                    }
                };
                Preview::new(picture).map(Some)
            },
            move |c, result| {
                let Some(preview) = result else { return };
                let replace = !batch.items.is_empty();
                batch.items.push(Arc::new(preview));
                c.preview_pictures(batch, replace);
            },
        );
    }

    fn preview_pictures(&mut self, batch: Pictures, replace: bool) {
        if batch.room != self.state.active || !self.state.writable {
            return self.tool_error("当前无法发言");
        }
        self.tools.pictures.remove(&batch.room);
        let mut p = Page::new("图片预览");
        p.note("发送至", &self.state.title);
        let caption = p.text("图片说明（随最后一张发送）", &batch.caption);
        for (i, image) in batch.items.iter().enumerate() {
            let (width, height) = image.dimensions;
            p.image(format!("图片 {} · {width} × {height}", i + 1), &image.png);
            let editable = batch.clone();
            p.button(
                format!("编辑第 {} 张", i + 1),
                "框选、标注和马赛克",
                move |c, fields| {
                    let mut editable = editable.clone();
                    editable.caption.clone_from(&fields[caption]);
                    c.edit_picture(editable, i);
                },
            );
            let batch = batch.clone();
            p.button(format!("移除第 {} 张", i + 1), "", move |c, f| {
                let mut batch = batch.clone();
                batch.items.remove(i);
                if batch.items.is_empty() {
                    c.tools.history.pop();
                    return c.present_tool();
                }
                batch.caption.clone_from(&f[caption]);
                c.preview_pictures(batch, true);
            });
        }
        if batch.items.len() < MAX_PICTURES {
            batch.add_controls(&mut p, caption);
        }
        p.preview = Some(PictureDraft {
            batch: batch.clone(),
            caption,
        });
        p.button(
            "暂存并关闭",
            "可在本会话的文件与语音中继续编辑，退出账号后清除",
            |c, _| {
                c.park_preview();
                c.close_tools();
            },
        );
        if let Some(draft) = batch
            .draft
            .as_ref()
            .filter(|d| d.picture_caption().is_none())
        {
            let label = if draft.markdown {
                "另发正文 · Markdown"
            } else {
                "另发正文"
            };
            p.note(label, &draft.text);
            let send = if draft.mention_all {
                "发送图片和正文并提醒所有人"
            } else {
                "发送图片和正文"
            };
            batch.clone().send_button(&mut p, caption, send.into());
            let mut only = batch;
            only.draft = None;
            only.send_button(&mut p, caption, "只发送图片，保留正文".into());
        } else {
            let label = format!("确认发送 {} 张图片", batch.items.len());
            batch.send_button(&mut p, caption, label);
        }
        if replace {
            self.replace_tool(p)
        } else {
            self.show_tool(p)
        }
    }
}

impl Pictures {
    fn send_button(self, p: &mut Page, caption: usize, label: String) {
        p.button(label, "", move |c, fields| {
            if self.room != c.state.active || !c.state.writable {
                return c.tool_error("当前无法发言");
            }
            if let Some(draft) = self.draft.as_ref()
                && draft.picture_caption().is_none()
                && !c.can_send_after_upload(draft)
            {
                return c.tool_error("草稿或权限已变化，请返回检查正文");
            }
            let mut batch = self.clone();
            batch.caption.clone_from(&fields[caption]);
            c.media_task(false, move |_| batch.prepare(), Chat::upload_batch);
        });
    }

    fn add_controls(&self, p: &mut Page, caption: usize) {
        for (source, label, detail) in [
            (ImageSource::Clipboard, "粘贴图片", "预览后确认发送"),
            (
                ImageSource::Screen,
                "截取屏幕",
                "3 秒后截取全屏，预览后确认发送",
            ),
        ] {
            let batch = self.clone();
            p.button(label, detail, move |c, f| {
                let mut batch = batch.clone();
                batch.caption.clone_from(&f[caption]);
                batch.use_draft(c);
                c.stage_picture(batch, source);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{account, click, wait};

    fn preview() -> Arc<Preview> {
        let p = Picture::stage(image::RgbaImage::new(32, 16), (32, 16)).unwrap();
        Arc::new(Preview::new(p).unwrap())
    }

    #[test]
    fn interrupted_preview_keeps_the_caption_and_reply_until_logout() {
        let mut chat = Chat::default();
        chat.state.online = true;
        chat.state.user = 1;
        chat.state.active = 8;
        chat.state.writable = true;
        let image = preview();
        let path = image.path.clone();
        chat.preview_pictures(
            Pictures {
                room: 8,
                reply: 42,
                caption: String::new(),
                draft: None,
                items: vec![image],
            },
            false,
        );
        let page = &chat.state.tools;
        let index = page
            .rows
            .iter()
            .position(|r| r.kind == ToolKind::Text)
            .unwrap();
        chat.dispatch(Action::ToolInput {
            generation: page.generation,
            index: index as i32,
            text: " 最新说明 ".into(),
        });
        chat.event(Event::Offline);
        assert!(chat.state.tools.title.is_empty());
        assert!(path.exists());
        chat.state.online = true;
        chat.send_media(0);
        click(&mut chat, "继续编辑 1 张暂存图片");
        assert_eq!(chat.state.tools.rows[index].detail, " 最新说明 ");
        chat.event(Event::Offline);
        assert_eq!(chat.tools.pictures[&8].reply, 42);
        chat.event(Event::LoggedOut(String::new()));
        assert!(!path.exists());
    }

    #[test]
    fn removing_and_parking_previews_keeps_only_the_intended_files() {
        let mut chat = Chat::default();
        chat.state.online = true;
        chat.state.user = 1;
        chat.state.active = 8;
        chat.state.writable = true;
        let items = vec![preview(), preview()];
        let paths: Vec<_> = items.iter().map(|p| p.path.clone()).collect();
        chat.send_media(0);
        chat.preview_pictures(
            Pictures {
                room: 8,
                reply: 2,
                caption: "说明".into(),
                draft: None,
                items,
            },
            false,
        );
        click(&mut chat, "移除第 1 张");
        assert!(!paths[0].exists() && paths[1].exists());
        click(&mut chat, "暂存并关闭");
        chat.state.active = 9;
        chat.send_media(0);
        assert!(
            !chat
                .state
                .tools
                .rows
                .iter()
                .any(|r| r.label.contains("暂存图片"))
        );
        chat.close_tools();
        chat.state.active = 8;
        chat.send_media(0);
        click(&mut chat, "继续编辑 1 张暂存图片");
        assert!(chat.state.tools.rows.iter().any(|r| r.detail == "说明"));
        click(&mut chat, "移除第 1 张");
        assert!(!paths[1].exists() && chat.tools.pictures.is_empty());
    }

    #[test]
    fn caption_stays_with_the_original_reply() {
        let mut chat = Chat::at(String::new());
        chat.drafts.edit(7, |draft| {
            draft.reply_to = 42;
            draft.text = "给原消息的回复".into();
        });
        let mut batch = Pictures {
            room: 7,
            reply: 99,
            caption: String::new(),
            draft: None,
            items: vec![],
        };
        batch.use_draft(&chat);
        assert!(batch.draft.is_none() && batch.caption.is_empty());
        batch.reply = 42;
        batch.use_draft(&chat);
        assert_eq!(batch.caption, "给原消息的回复");
    }

    #[test]
    #[ignore = "需要 CHAT_TEST_URL 指向隔离的聊天与 S3 服务"]
    fn retry_only_unsent_pictures() {
        let mut chat = account("images");
        assert!(chat.dispatch(Action::Create {
            title: "多图".into()
        }));
        wait(&mut chat, |s| s.owner && s.writable);
        let items = vec![preview(), preview()];
        let paths: Vec<_> = items.iter().map(|p| p.path.clone()).collect();
        let room = chat.state.active;
        chat.edit(room, "  最后一张  ".into());
        let mut batch = Pictures {
            room,
            reply: 0,
            caption: String::new(),
            draft: None,
            items: vec![],
        };
        batch.use_draft(&chat);
        batch.items = items;
        let jobs = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(batch.prepare())
            .unwrap();
        // 第一张成功后，第二张在开始读取时失败。恢复原文件后从上传页重试。
        let hidden = paths[1].with_extension("bak");
        std::fs::rename(&paths[1], &hidden).unwrap();
        chat.send_media(0);
        chat.upload_batch(jobs);
        wait(&mut chat, |s| !s.tools.error.is_empty());
        assert_eq!(chat.state.messages.len(), 1);
        assert_eq!(chat.state.draft, "  最后一张  ");
        assert!(!paths[0].exists());
        std::fs::rename(hidden, &paths[1]).unwrap();
        click(&mut chat, "失败后重试");
        wait(&mut chat, |s| {
            s.tools.title.is_empty() && s.messages.len() >= 2
        });
        assert_eq!(chat.state.messages.len(), 2);
        assert!(!chat.state.messages[0].body.contains("最后一张"));
        assert!(chat.state.messages[1].body.contains("最后一张"));
        assert!(chat.state.draft.is_empty());
        assert!(!paths[1].exists());
    }

    #[test]
    #[ignore = "需要 CHAT_TEST_URL 指向隔离的聊天与 S3 服务"]
    fn special_picture_text_respects_the_confirmed_draft() {
        let mut chat = account("pictext");
        assert!(chat.dispatch(Action::Create {
            title: "图片和正文".into()
        }));
        wait(&mut chat, |s| s.owner && s.writable);
        let room = chat.state.active;
        let compose = |chat: &mut Chat, text: &str| {
            chat.edit(room, text.into());
            chat.drafts.edit(room, |d| d.markdown = true);
            let mut pictures = Pictures::new(room, 0);
            pictures.use_draft(chat);
            assert!(pictures.caption.is_empty());
            pictures.items.push(preview());
            chat.preview_pictures(pictures, false);
        };

        compose(&mut chat, "**说明**");
        click(&mut chat, "发送图片和正文");
        wait(&mut chat, |s| {
            s.tools.title.is_empty() && s.messages.len() >= 2
        });
        assert_eq!(chat.state.messages[1].body, "说明");
        assert!(chat.state.draft.is_empty());

        compose(&mut chat, "**旧草稿**");
        click(&mut chat, "发送图片和正文");
        chat.edit(room, "新草稿".into());
        wait(&mut chat, |s| {
            s.tools.title.is_empty() && s.messages.len() >= 3
        });
        assert_eq!(chat.state.draft, "新草稿");
        assert_eq!(chat.state.messages.len(), 3);

        compose(&mut chat, "**仅图片**");
        click(&mut chat, "只发送图片，保留正文");
        wait(&mut chat, |s| {
            s.tools.title.is_empty() && s.messages.len() >= 4
        });
        assert_eq!(chat.state.draft, "**仅图片**");
        assert_eq!(chat.state.messages.len(), 4);
    }
}
