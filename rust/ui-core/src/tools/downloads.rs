use super::*;
use chat_client::DownloadSource;
use chat_ui_media::downloads::{self, Action as DownloadAction};

#[derive(Clone, Copy)]
pub(super) enum Listing {
    All,
    Attachment(DownloadSource),
}

impl Chat {
    pub(super) fn download_controls(p: &mut Page, source: DownloadSource, name: &str) {
        let name = name.to_owned();
        p.button("另存为", "", move |c, _| {
            let name = name.clone();
            c.media_task(
                false,
                move |_| async move { Ok(downloads::choose_path(&name).await) },
                move |c, picked| {
                    if let Some(path) = picked {
                        c.save_download(source, &path);
                    }
                },
            );
        });
        p.button(
            "下载任务",
            "查看此附件的保存位置和进度",
            move |c, _| c.show_downloads(Listing::Attachment(source)),
        );
    }

    fn save_download(&mut self, source: DownloadSource, path: &std::path::Path) {
        let Some(session) = &self.session else { return };
        match self.downloads.save(&session.client, source, path) {
            Ok(()) => self.show_downloads(Listing::Attachment(source)),
            Err(e) => self.tool_error(e),
        }
    }

    pub(super) fn show_downloads(&mut self, listing: Listing) {
        self.show_tool(self.download_page(listing));
    }

    fn download_page(&self, listing: Listing) -> Page {
        let mut page = Page::new("下载任务");
        page.kind = PageKind::Downloads(listing);
        for task in self.downloads.tasks() {
            if matches!(listing, Listing::Attachment(source) if source != task.source) {
                continue;
            }
            let id = task.id;
            page.note(task.path.display().to_string(), task.description());
            for &action in task.actions() {
                let click = move |c: &mut Chat, _: &[String]| {
                    let Some(session) = &c.session else { return };
                    let result = c.downloads.perform(&session.client, id, action);
                    c.replace_tool(c.download_page(listing));
                    if let Err(reason) = result {
                        c.tool_error(reason);
                    }
                };
                if action == DownloadAction::Replace {
                    page.danger(action.label(), "将替换上方路径中的文件", click);
                } else {
                    page.button(action.label(), "", click);
                }
            }
        }
        if page.view.rows.is_empty() {
            page.note("暂无下载任务", "");
        }
        page
    }

    pub(crate) fn poll_downloads(&mut self) -> bool {
        if !self.downloads.poll() {
            return false;
        }
        if let Some(PageKind::Downloads(listing)) = self.tools.history.last().map(|page| &page.kind)
        {
            self.replace_tool(self.download_page(*listing));
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{account, click, wait};
    use std::fs;

    #[test]
    #[ignore = "需要 CHAT_TEST_URL 指向隔离的聊天与 S3 服务"]
    fn cancel_conflict_retry_and_replace_download() {
        let mut chat = account("files");
        assert!(chat.dispatch(Action::Create {
            title: "下载".into()
        }));
        wait(&mut chat, |s| s.owner && s.writable);
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("消息.bin");
        let path = dir.path().join("下载.bin");
        let bytes = vec![17; 4 * 1024 * 1024 + 7];
        fs::write(&original, &bytes).unwrap();
        let job = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(chat_client::Upload::prepare(
                chat.state.active,
                0,
                &original,
                None,
            ))
            .unwrap();
        chat.send_media(0);
        chat.resume_upload(job);
        wait(&mut chat, |s| {
            s.messages.len() == 1 && s.tools.title.is_empty()
        });
        let source = DownloadSource {
            conversation: chat.state.active,
            message: chat.state.messages[0].id,
            item: None,
        };
        chat.save_download(source, &path);
        chat.save_download(source, &path);
        assert!(!chat.state.tools.error.is_empty());
        click(&mut chat, "取消下载");
        assert!(!path.exists());
        click(&mut chat, "重试下载");
        fs::write(&path, b"new file").unwrap();
        wait(&mut chat, |s| {
            s.tools.rows.iter().any(|r| r.label == "重试下载")
        });
        assert_eq!(fs::read(&path).unwrap(), b"new file");
        click(&mut chat, "重试下载");
        click(&mut chat, "确认覆盖");
        chat.close_tools();
        wait(&mut chat, |_| fs::read(&path).is_ok_and(|v| v == bytes));
        assert!(chat.dispatch(Action::Tools));
        click(&mut chat, "下载任务");
        assert!(chat.state.tools.rows.iter().any(|r| r.label == "打开文件"));
        assert!(
            chat.state
                .tools
                .rows
                .iter()
                .any(|r| r.label == "打开所在目录")
        );
        chat.close_tools();
        chat.save_download(source, &path);
        wait(&mut chat, |s| {
            s.tools.rows.iter().any(|r| r.detail.contains("已被替换"))
        });
        assert_eq!(
            chat.state
                .tools
                .rows
                .iter()
                .filter(|r| r.label == "打开文件")
                .count(),
            1
        );
        fs::write(&path, b"other").unwrap();
        click(&mut chat, "打开文件");
        assert!(!chat.state.tools.error.is_empty());
        assert_eq!(fs::read(path).unwrap(), b"other");
    }
}
