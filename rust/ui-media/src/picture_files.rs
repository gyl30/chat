//! 保存在本机的消息缩略图，重启后不必重新下载原图。
use crate::thumbnails::Thumbnail;
use chat_client::{Event, PICTURES, conversations::ListUpdate, private_directory};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

/// 本机所有账号共用的上限。
const LIMIT: u64 = 200 * 1024 * 1024;

/// 一个账号的缩略图，按 `pictures/会话/消息.png` 存放。
#[derive(Clone)]
pub struct PictureFiles(Arc<Shared>);

struct Shared {
    account: PathBuf,
    removals: Mutex<Removals>,
}

/// 发生过的删除次数，防止下载途中撤回的图片在删除之后又被写入。
#[derive(Default)]
struct Removals {
    everywhere: u64,
    rooms: HashMap<i64, RoomRemovals>,
}

#[derive(Default)]
struct RoomRemovals {
    count: u64,
    through: i64,
}

impl Removals {
    fn count(&self, conversation: i64) -> u64 {
        self.everywhere + self.rooms.get(&conversation).map_or(0, |room| room.count)
    }
}

impl PictureFiles {
    pub fn new(account: &Path) -> Self {
        Self(Arc::new(Shared {
            account: account.to_owned(),
            removals: Mutex::default(),
        }))
    }

    fn room(&self, conversation: i64) -> PathBuf {
        self.0.account.join(PICTURES).join(conversation.to_string())
    }

    fn path(&self, conversation: i64, message: i64) -> PathBuf {
        self.room(conversation).join(format!("{message}.png"))
    }

    pub(crate) fn removals(&self, conversation: i64) -> u64 {
        self.0.removals.lock().unwrap().count(conversation)
    }

    /// 读取缩略图，并记为最近使用。文件缺失或损坏时为空。
    pub(crate) fn load(&self, conversation: i64, message: i64) -> Option<Thumbnail> {
        let path = self.path(conversation, message);
        let thumbnail = Thumbnail::from_png(&fs::read(&path).ok()?)?;
        if let Ok(file) = fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(thumbnail)
    }

    /// 保存缩略图。撤回或离开会话使旧下载失效，清空历史只影响指定位置及之前的消息。
    pub(crate) fn save(
        &self,
        conversation: i64,
        message: i64,
        thumbnail: &Thumbnail,
        removals: u64,
    ) -> io::Result<()> {
        let dir = self.room(conversation);
        private_directory(&dir)?;
        let file = tempfile::NamedTempFile::new_in(&dir)?;
        fs::write(file.path(), thumbnail.png())?;
        {
            let current = self.0.removals.lock().unwrap();
            let room = current.rooms.get(&conversation);
            if current.count(conversation) != removals || room.is_some_and(|r| message <= r.through)
            {
                return Ok(());
            }
            file.persist(self.path(conversation, message))?;
        }
        self.prune(LIMIT)
    }

    /// 撤回消息、清空记录或离开会话后删除对应的缩略图。
    pub fn observe(&self, event: &Event) {
        match event {
            Event::Notification(kind, update) => match kind.as_str() {
                "message_updated" => self.remove_retracted(&update["conversation"], update),
                "conversation" | "conversation_view"
                    if update["removed"] == true || update["action"] == "clear" =>
                {
                    let Some(conversation) = update["conversation"].as_i64() else {
                        return;
                    };
                    match update["through"].as_i64() {
                        Some(through) if update["removed"] != true => {
                            self.remove_through(conversation, through);
                        }
                        _ => self.remove_room(conversation),
                    }
                }
                _ => {}
            },
            // 服务端不通知发起撤回的连接。
            Event::Reply {
                method: "delete_message",
                params,
                ..
            } => {
                if let (Some(conversation), Some(id)) =
                    (params["conversation"].as_i64(), params["message"].as_i64())
                {
                    self.remove_message(conversation, id);
                }
            }
            Event::Conversations(update) if update.replace || !update.removed.is_empty() => {
                self.list(update);
            }
            // 注销账号后，进行中的下载不能重新建立已删除的目录。
            Event::LoggedOut(_) => self.0.removals.lock().unwrap().everywhere += 1,
            // 离线期间的撤回和清空没有通知，在历史记录中才能看到。
            Event::Reply {
                method: "get_messages",
                params,
                result,
            } => {
                for message in result["messages"].as_array().into_iter().flatten() {
                    self.remove_retracted(&params["conversation"], message);
                }
                if let (Some(conversation), Some(through)) = (
                    params["conversation"].as_i64(),
                    result["visible_after"].as_i64(),
                ) {
                    self.remove_through(conversation, through);
                }
            }
            _ => {}
        }
    }

    fn remove_retracted(&self, conversation: &Value, message: &Value) {
        if message["deleted"] == true
            && let (Some(conversation), Some(id)) = (conversation.as_i64(), message["id"].as_i64())
        {
            self.remove_message(conversation, id);
        }
    }

    fn remove_message(&self, conversation: i64, message: i64) {
        let mut removals = self.0.removals.lock().unwrap();
        removals.rooms.entry(conversation).or_default().count += 1;
        let _ = fs::remove_file(self.path(conversation, message));
    }

    /// 删除已清空的消息，`through` 为清空位置。
    fn remove_through(&self, conversation: i64, through: i64) {
        if through <= 0 {
            return;
        }
        {
            let mut removals = self.0.removals.lock().unwrap();
            let room = removals.rooms.entry(conversation).or_default();
            if through <= room.through {
                return;
            }
            room.through = through;
        }
        for path in entries(&self.room(conversation)).unwrap_or_default() {
            if thumbnail_id(&path).is_some_and(|message| message <= through) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// 删除离线期间已离开的会话。
    fn list(&self, update: &ListUpdate) {
        let listed: HashSet<_> = update
            .conversations
            .iter()
            .filter_map(|c| c["id"].as_i64())
            .collect();
        for path in entries(&self.0.account.join(PICTURES)).unwrap_or_default() {
            if let Some(conversation) = named(&path)
                .filter(|id| update.removed.contains(id) || update.replace && !listed.contains(id))
            {
                self.remove_room(conversation);
            }
        }
    }

    fn remove_room(&self, conversation: i64) {
        let mut removals = self.0.removals.lock().unwrap();
        let room = removals.rooms.entry(conversation).or_default();
        room.count += 1;
        room.through = 0;
        let _ = fs::remove_dir_all(self.room(conversation));
    }

    /// 本机所有账号的图片目录。
    fn directories(&self) -> io::Result<Vec<PathBuf>> {
        let Some(root) = self.0.account.parent() else {
            return Ok(Vec::new());
        };
        Ok(entries(root)?
            .into_iter()
            .map(|account| account.join(PICTURES))
            .filter(|dir| dir.is_dir())
            .collect())
    }

    /// 删除本机所有账号的缩略图。
    pub fn clear(&self) -> io::Result<()> {
        let mut removals = self.0.removals.lock().unwrap();
        removals.everywhere += 1;
        self.directories()?.iter().try_for_each(fs::remove_dir_all)
    }

    /// 总大小超过上限时，从最久没有显示的图片开始删除。
    fn prune(&self, limit: u64) -> io::Result<()> {
        let mut files = Vec::new();
        for dir in self.directories()? {
            for room in entries(&dir)? {
                for path in entries(&room)? {
                    if thumbnail_id(&path).is_some()
                        && let Ok(meta) = fs::symlink_metadata(&path)
                        && meta.is_file()
                    {
                        files.push((meta.modified()?, meta.len(), path));
                    }
                }
            }
        }
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        if total <= limit {
            return Ok(());
        }
        files.sort_unstable();
        for (_, size, path) in files {
            if total <= limit {
                break;
            }
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => continue,
                _ => total -= size,
            }
        }
        Ok(())
    }
}

/// 会话目录或图片文件对应的编号。
fn named(path: &Path) -> Option<i64> {
    path.file_stem()?.to_str()?.parse().ok()
}

fn thumbnail_id(path: &Path) -> Option<i64> {
    if path.extension()? != "png" {
        return None;
    }
    named(path)
}

/// 目录中的路径，目录不存在或不是目录时为空。
fn entries(dir: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(dir) {
        Ok(entries) => entries.map(|entry| Ok(entry?.path())).collect(),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumbnails::Status;
    use chat_client::{Client, Ending, Login};
    use serde_json::json;
    use std::time::Duration;

    fn picture() -> Thumbnail {
        Thumbnail::new(image::RgbaImage::from_pixel(8, 6, image::Rgba([9, 80, 200, 255])).into())
    }

    fn login() -> Login {
        Login {
            server: "invalid".into(),
            username: String::new(),
            password: String::new(),
            register: false,
        }
    }

    fn save(files: &PictureFiles, conversation: i64, message: i64) {
        let removals = files.removals(conversation);
        files
            .save(conversation, message, &picture(), removals)
            .unwrap();
    }

    fn saved(files: &PictureFiles, conversation: i64, message: i64) -> bool {
        files.path(conversation, message).exists()
    }

    #[tokio::test]
    async fn a_saved_picture_is_shown_without_a_download() {
        let root = tempfile::tempdir().unwrap();
        let account = root.path().join("a");
        let (commands, receiver) = tokio::sync::mpsc::channel(1);
        drop(receiver);
        // 地址无效，不会连接，只借此安装传输所需的加密实现。
        assert!(Client::connect(login()).is_err());
        let transfer = Client::from_parts(commands, account.clone())
            .transfer()
            .unwrap();
        save(&PictureFiles::new(&account), 7, 3);
        let files = PictureFiles::new(&account);
        let shown = Thumbnail::load(&transfer, &files, 7, 3).await.ok().unwrap();
        assert_eq!(shown.into_pixels(), picture().into_pixels());
        fs::write(files.path(7, 3), b"broken").unwrap();
        let broken = Thumbnail::load(&transfer, &files, 7, 3).await;
        assert_eq!(broken.err(), Some(Status::Failed), "损坏的文件应重新下载");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            save(&files, 7, 3);
            let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(files.room(7)), 0o700);
            assert_eq!(mode(files.path(7, 3)), 0o600);
        }
    }

    #[test]
    fn retracted_and_cleared_pictures_are_deleted() {
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        for (conversation, message) in [(7, 1), (7, 2), (7, 3), (8, 4), (9, 5)] {
            save(&files, conversation, message);
        }
        let started = files.removals(7);
        files.observe(&Event::Notification(
            "message_updated".into(),
            json!({"conversation":7,"id":1,"deleted":true}),
        ));
        files.observe(&Event::Notification(
            "message_updated".into(),
            json!({"conversation":7,"id":3,"caption":"修改"}),
        ));
        files.observe(&Event::Reply {
            method: "get_messages",
            params: json!({"conversation":7}),
            result: json!({"messages":[{"id":2,"deleted":true},{"id":3}]}),
        });
        assert!(!saved(&files, 7, 1) && !saved(&files, 7, 2) && saved(&files, 7, 3));
        files.save(7, 1, &picture(), started).unwrap();
        assert!(!saved(&files, 7, 1), "撤回之后完成的下载不再保存");
        files.observe(&Event::Notification(
            "conversation_view".into(),
            json!({"conversation":7,"action":"clear"}),
        ));
        files.observe(&Event::Notification(
            "conversation".into(),
            json!({"conversation":8,"removed":true}),
        ));
        assert!(!saved(&files, 7, 3) && !saved(&files, 8, 4) && saved(&files, 9, 5));
        save(&files, 7, 6);
        assert!(saved(&files, 7, 6));
    }

    #[test]
    fn changes_made_while_offline_or_by_this_client_are_applied() {
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        for (conversation, message) in [(7, 1), (7, 2), (7, 3), (8, 4), (9, 5)] {
            save(&files, conversation, message);
        }
        let reply = |method, params, result| {
            files.observe(&Event::Reply {
                method,
                params,
                result,
            });
        };
        reply(
            "get_messages",
            json!({"conversation":7}),
            json!({"messages":[],"visible_after":1}),
        );
        assert!(!saved(&files, 7, 1) && saved(&files, 7, 2));
        reply(
            "delete_message",
            json!({"conversation":7,"message":2}),
            json!({}),
        );
        assert!(!saved(&files, 7, 2) && saved(&files, 7, 3));
        files.observe(&Event::Conversations(ListUpdate {
            conversations: vec![json!({"id":7})],
            ..ListUpdate::default()
        }));
        assert!(saved(&files, 8, 4), "只收到了变化的会话");
        files.observe(&Event::Conversations(ListUpdate {
            replace: true,
            conversations: vec![json!({"id":7}), json!({"id":9})],
            ..ListUpdate::default()
        }));
        assert!(saved(&files, 7, 3) && !saved(&files, 8, 4) && saved(&files, 9, 5));
        files.observe(&Event::Conversations(ListUpdate {
            removed: vec![9],
            ..ListUpdate::default()
        }));
        assert!(!saved(&files, 9, 5));
        let started = files.removals(7);
        files.observe(&Event::LoggedOut(Ending::Deleted));
        files.save(7, 6, &picture(), started).unwrap();
        assert!(!saved(&files, 7, 6));
    }

    #[test]
    fn clearing_history_only_discards_thumbnails_through_the_cutoff() {
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        save(&files, 7, 1);
        save(&files, 7, 3);
        let source = files.room(7).join("1.jpg");
        fs::write(&source, b"original").unwrap();
        let pending = tempfile::NamedTempFile::new_in(files.room(7)).unwrap();
        let started = files.removals(7);
        files.observe(&Event::Notification(
            "conversation_view".into(),
            json!({"conversation":7,"action":"clear","through":2}),
        ));
        assert!(!saved(&files, 7, 1));
        assert!(saved(&files, 7, 3), "清空位置之后的图片应保留");
        files.save(7, 2, &picture(), started).unwrap();
        files.save(7, 4, &picture(), started).unwrap();
        assert!(!saved(&files, 7, 2) && saved(&files, 7, 4));
        assert_eq!(fs::read(source).unwrap(), b"original");
        assert!(pending.path().exists());
    }

    #[test]
    fn a_late_download_cannot_restore_offline_cleared_history() {
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        let started = files.removals(7);
        for through in [3, 1] {
            files.observe(&Event::Reply {
                method: "get_messages",
                params: json!({"conversation":7}),
                result: json!({"messages":[],"visible_after":through}),
            });
        }
        files.save(7, 3, &picture(), started).unwrap();
        assert!(!saved(&files, 7, 3), "离线清空的图片不应被迟到的下载写回");
        save(&files, 8, 2);
        assert!(saved(&files, 8, 2));
    }

    #[test]
    fn pruning_only_evicts_published_thumbnails() {
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        save(&files, 7, 1);
        let pending = tempfile::NamedTempFile::new_in(files.room(7)).unwrap();
        fs::write(pending.path(), b"pending").unwrap();
        files.prune(0).unwrap();
        assert!(!saved(&files, 7, 1));
        assert!(pending.path().exists(), "不能淘汰正在写入的临时文件");
    }

    #[cfg(unix)]
    #[test]
    fn pruning_skips_a_locked_room_to_meet_the_limit() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let files = PictureFiles::new(&root.path().join("a"));
        save(&files, 7, 1);
        save(&files, 8, 2);
        let oldest = fs::File::options()
            .write(true)
            .open(files.path(7, 1))
            .unwrap();
        oldest
            .set_modified(SystemTime::now() - Duration::from_secs(30))
            .unwrap();
        let size = oldest.metadata().unwrap().len();
        fs::set_permissions(files.room(7), fs::Permissions::from_mode(0o500)).unwrap();
        let result = files.prune(size);
        fs::set_permissions(files.room(7), fs::Permissions::from_mode(0o700)).unwrap();
        result.unwrap();
        assert_ne!(
            saved(&files, 7, 1),
            saved(&files, 8, 2),
            "容量只能保留一张图片"
        );
    }

    #[test]
    fn the_limit_and_clearing_cover_every_account() {
        let root = tempfile::tempdir().unwrap();
        let [a, b] = ["a", "b"].map(|name| PictureFiles::new(&root.path().join(name)));
        let other = root.path().join("a/local.sqlite");
        for (age, files, message) in [(30, &a, 1), (20, &b, 2), (10, &a, 3)] {
            save(files, 7, message);
            let file = fs::File::options().write(true).open(files.path(7, message));
            let modified = SystemTime::now() - Duration::from_secs(age);
            file.unwrap().set_modified(modified).unwrap();
        }
        fs::write(&other, b"data").unwrap();
        fs::write(root.path().join("a/pictures/.DS_Store"), b"").unwrap();
        let size = fs::metadata(a.path(7, 1)).unwrap().len();
        assert!(a.load(7, 1).is_some());
        a.prune(size * 2).unwrap();
        assert!(saved(&a, 7, 1), "刚显示过的图片应保留");
        assert!(!saved(&b, 7, 2) && saved(&a, 7, 3));
        save(&b, 7, 2);
        a.clear().unwrap();
        assert!(!saved(&a, 7, 1) && !saved(&b, 7, 2) && other.exists());
        a.clear().unwrap();
    }
}
