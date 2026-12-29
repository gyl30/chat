//! 窗口只接收可展示的行。操作、对象编号、输入与请求回调留在当前会话。
mod account;
mod clipboard;
mod contacts;
mod downloads;
mod groups;
mod media;
mod notifications;
pub use media::image_pixels;
mod messages;
mod picture;
mod queue;
mod rooms;
mod sketch;
pub use sketch::Sketch;

use super::*;
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Button,
    Danger,
    Field,
    /// 可换行的正文。
    Text,
    Secret,
    Note,
    Image,
    Canvas,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToolRow {
    pub kind: ToolKind,
    pub label: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<char>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ToolPage {
    pub generation: i32,
    pub title: String,
    pub rows: Vec<ToolRow>,
    #[serde(skip)]
    pub sketch: Option<Sketch>,
    pub zoomable: bool,
    pub busy: bool,
    pub error: String,
}

impl ToolPage {
    pub fn shortcut(&self, key: char) -> Option<i32> {
        let index = self
            .rows
            .iter()
            .position(|r| r.shortcut == Some(key.to_ascii_lowercase()))?;
        (!self.busy).then_some(index as i32)
    }
}

type Stroke = dyn Fn(&mut Chat, &[String], Vec<[f32; 2]>) + Send + Sync;
type Click = dyn Fn(&mut Chat, &[String]) + Send + Sync;
type Completion = Box<dyn FnOnce(&mut Chat) + Send + Sync>;
type Request = std::pin::Pin<Box<dyn Future<Output = Result<Completion, String>> + Send + Sync>>;

#[derive(Default)]
enum PageKind {
    #[default]
    Static,
    Menu,
    Queue,
    LoginDevices {
        stale: bool,
    },
    Message(Box<messages::MessagePage>),
    Picture(picture::Preview),
    Voters(i64),
    Downloads(downloads::Listing),
}

#[derive(Default)]
struct Page {
    view: ToolPage,
    kind: PageKind,
    buttons: Vec<Option<Arc<Click>>>,
    inputs: Vec<String>,
    edited: bool,
    stroke: Option<Arc<Stroke>>,
    preview: Option<clipboard::PictureDraft>,
}

impl Page {
    fn new(title: impl Into<String>) -> Self {
        Self {
            view: ToolPage {
                title: title.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn row(
        &mut self,
        kind: ToolKind,
        label: impl Into<String>,
        detail: impl Into<String>,
        click: Option<Arc<Click>>,
    ) -> usize {
        let index = self.view.rows.len();
        let detail = detail.into();
        self.inputs
            .push(if matches!(kind, ToolKind::Field | ToolKind::Text) {
                detail.clone()
            } else {
                String::new()
            });
        self.view.rows.push(ToolRow {
            kind,
            label: label.into(),
            detail,
            shortcut: None,
        });
        self.buttons.push(click);
        index
    }
    fn note(&mut self, label: impl Into<String>, detail: impl Into<String>) {
        self.row(ToolKind::Note, label, detail, None);
    }
    fn image(&mut self, label: impl Into<String>, data: &[u8]) {
        self.row(ToolKind::Image, label, media::image_uri(data), None);
    }
    fn field(&mut self, label: impl Into<String>, initial: impl Into<String>) -> usize {
        self.row(ToolKind::Field, label, initial, None)
    }
    fn text(&mut self, label: impl Into<String>, initial: impl Into<String>) -> usize {
        self.row(ToolKind::Text, label, initial, None)
    }
    fn secret(&mut self, label: impl Into<String>) -> usize {
        self.row(ToolKind::Secret, label, "", None)
    }
    fn button(
        &mut self,
        label: impl Into<String>,
        detail: impl Into<String>,
        click: impl Fn(&mut Chat, &[String]) + Send + Sync + 'static,
    ) {
        self.row(ToolKind::Button, label, detail, Some(Arc::new(click)));
    }
    fn danger(
        &mut self,
        label: impl Into<String>,
        detail: impl Into<String>,
        click: impl Fn(&mut Chat, &[String]) + Send + Sync + 'static,
    ) {
        self.row(ToolKind::Danger, label, detail, Some(Arc::new(click)));
    }

    /// 离开页面前保留正文，清除密码。
    fn keep_inputs(&mut self) {
        for (row, input) in self.view.rows.iter_mut().zip(&mut self.inputs) {
            match row.kind {
                ToolKind::Secret => *input = String::new(),
                ToolKind::Field | ToolKind::Text => row.detail.clone_from(input),
                _ => {}
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Navigator {
    history: Vec<Page>,
    /// 断线时正在编辑的页面，按当时打开的会话保存。
    suspended: std::collections::HashMap<i64, Vec<Page>>,
    pictures: std::collections::HashMap<i64, clipboard::Pictures>,
    request: Option<Request>,
    upload: Option<i64>,
}

fn writable(c: &Chat, id: i64) -> bool {
    c.state
        .rooms
        .iter()
        .any(|r| r.id == id && r.posting.writable())
}

impl Chat {
    pub(super) fn tool_menu(&mut self) {
        self.show_tool(self.menu_page());
    }

    pub(super) fn refresh_tool_menu(&mut self) {
        self.refresh_queue(false);
        if !matches!(
            self.tools.history.first().map(|p| &p.kind),
            Some(PageKind::Menu)
        ) {
            return;
        }
        if self.tools.history.len() == 1 && self.tools.request.is_some() {
            return;
        }
        let next = self.menu_page();
        if self.tools.history[0].view.rows == next.view.rows {
            return;
        }
        self.tools.history[0] = next;
        if self.tools.history.len() == 1 {
            self.present_tool();
        }
    }

    fn menu_page(&self) -> Page {
        let mut p = Page::new("工具");
        p.kind = PageKind::Menu;
        p.button("联系人", "添加好友、好友申请与黑名单", |c, _| c.contacts());
        p.button("群聊", "创建或加入群聊", |c, _| c.groups());
        if let Some(room) = self.state.rooms.iter().find(|r| r.id == self.state.active) {
            let id = room.id;
            p.button("会话设置", &room.title, |c, _| c.room_settings());
            match room.readers {
                Readers::Group => p.button("群管理", "成员、公告与权限", move |c, _| {
                    c.group(id)
                }),
                Readers::Direct(user) => {
                    p.button("查看名片", "", move |c, _| c.contact_card(user))
                }
                _ => {}
            }
            p.button("消息操作", "查看记录、收藏与转发", |c, _| {
                c.messages()
            });
            if self.state.writable {
                p.button("撰写消息", "投票与格式化文本", |c, _| {
                    c.compose()
                });
                p.button("文件与语音", "发送附件或录制语音", |c, _| {
                    c.send_media(0)
                });
            }
        }
        p.button("搜索消息", "", |c, _| c.search());
        p.button("我的收藏", "", |c, _| c.bookmarks());
        p.button("会话分组", "", |c, _| c.folders());
        p.button(
            "草稿与发件箱",
            "查看草稿、重试发送与管理上传",
            |c, _| c.queue(),
        );
        p.button(
            "下载任务",
            "查看保存位置、进度与重试",
            |c, _| c.show_downloads(downloads::Listing::All),
        );
        p.button("桌面通知", "", |c, _| c.notification_settings());
        p.button(
            "清除图片缓存",
            "删除本机保存的聊天图片，查看时重新下载",
            |c, _| c.clear_picture_files(),
        );
        p.button("账号设置", &self.state.username, |c, _| c.account());
        let control = self.state.control_enter;
        p.button(
            if control {
                "改用 Enter 发送"
            } else {
                "改用 Ctrl+Enter 发送"
            },
            "Shift+Enter 始终换行",
            move |c, _| {
                if chat_ui_media::preferences::save("control_enter.json", !control).is_ok() {
                    c.state.control_enter = !control;
                    c.close_tools();
                } else {
                    c.tool_error("无法保存发送快捷键");
                }
            },
        );
        let reduce = self.state.reduce_motion;
        p.button(
            "减少动态效果",
            if reduce { "已启用" } else { "已关闭" },
            move |c, _| {
                if chat_ui_media::preferences::save("reduce_motion.json", !reduce).is_err() {
                    return c.tool_error("无法保存动态效果偏好");
                }
                c.state.reduce_motion = !reduce;
                c.close_tools();
            },
        );
        p.button("聊天背景", self.state.background.label(), |c, _| {
            c.backgrounds()
        });
        p.button("界面缩放", "重启后生效", |chat, _| {
            chat.scale_settings()
        });
        p
    }

    fn scale_settings(&mut self) {
        let mut p = Page::new("界面缩放");
        p.note("重启后生效", "自动模式跟随系统设置");
        let selected = UiScale::load();
        for scale in UiScale::ALL {
            p.button(
                scale.to_string(),
                if scale == selected { "已选择" } else { "" },
                move |chat, _| match scale.save() {
                    Ok(()) => chat.close_tools(),
                    Err(_) => chat.tool_error("无法保存界面缩放"),
                },
            );
        }
        self.show_tool(p);
    }

    fn backgrounds(&mut self) {
        let mut p = Page::new("聊天背景");
        for choice in chat_theme::Background::ALL {
            p.button(
                choice.label(),
                if choice == self.state.background {
                    "当前使用"
                } else {
                    ""
                },
                move |chat, _| match chat_ui_media::preferences::save("background.json", choice) {
                    Ok(()) => {
                        chat.state.background = choice;
                        chat.close_tools();
                    }
                    Err(_) => chat.tool_error("无法保存聊天背景"),
                },
            );
        }
        self.show_tool(p);
    }

    fn show_tool(&mut self, page: Page) {
        if let Some(previous) = self.tools.history.last_mut() {
            previous.keep_inputs();
        }
        self.tools.history.push(page);
        self.present_tool();
    }

    fn replace_tool(&mut self, page: Page) {
        self.tools.history.pop();
        self.show_tool(page);
    }

    fn present_tool(&mut self) {
        self.tools.request = None;
        if let Some(id) = self.tools.upload.take()
            && self.state.online
        {
            self.call("pause_attachment", json!({"upload":id}));
        }
        let generation = self.state.tools.generation.wrapping_add(1);
        self.state.tools = self
            .tools
            .history
            .last()
            .map(|p| p.view.clone())
            .unwrap_or_default();
        self.state.tools.generation = generation;
        self.refresh_login_devices();
    }

    pub(super) fn suspend_tools(&mut self) {
        let parked = self.park_preview();
        let mut pages = std::mem::take(&mut self.tools.history);
        if pages.is_empty() {
            return;
        }
        pages.retain(|page| page.edited);
        // 图片说明已随图片暂存，不再恢复其下的页面。
        if !parked && !pages.is_empty() {
            pages.iter_mut().for_each(Page::keep_inputs);
            self.tools
                .suspended
                .entry(self.state.active)
                .or_default()
                .append(&mut pages);
        }
        self.present_tool();
    }

    /// 会话列表刷新后再恢复，按钮点击时按最新权限重新检查。
    pub(super) fn restore_tools(&mut self) {
        if !self.state.online || !self.tools.history.is_empty() {
            return;
        }
        // 原会话已不存在时也要还给用户，以便取回文字。
        let rooms = &self.state.rooms;
        let room = self
            .tools
            .suspended
            .keys()
            .copied()
            .find(|id| *id == self.state.active || rooms.iter().all(|r| r.id != *id));
        if let Some(pages) = room.and_then(|id| self.tools.suspended.remove(&id)) {
            self.tools.history = pages;
            self.present_tool();
        }
    }

    pub(super) fn close_tools(&mut self) {
        if !self.tools.history.is_empty() {
            self.tools.history.clear();
            self.present_tool();
        }
    }

    pub(super) fn tool_action(&mut self, generation: i32, action: Action) -> bool {
        if self.state.tools.generation != generation || !self.state.online {
            return false;
        }
        let Some(page) = self.tools.history.last_mut() else {
            return false;
        };
        match action {
            Action::ToolClose { .. } => self.close_tools(),
            Action::ToolBack { .. } => {
                self.tools.history.pop();
                self.present_tool();
            }
            _ if self.state.tools.busy => return false,
            Action::ToolInput { index, text, .. } => {
                let i = index as usize;
                if !matches!(
                    page.view.rows.get(i).map(|r| r.kind),
                    Some(ToolKind::Field | ToolKind::Text | ToolKind::Secret)
                ) {
                    return false;
                }
                page.edited |= page.view.rows[i].kind != ToolKind::Secret && page.inputs[i] != text;
                page.inputs[i] = text;
                return false;
            }
            Action::ToolZoom { zoom_in, .. } => {
                let PageKind::Picture(view) = &page.kind else {
                    return false;
                };
                let next = view.zoom(zoom_in);
                self.refresh_picture(next);
            }
            Action::ToolStroke { points, .. } => {
                let Some(stroke) = page.stroke.clone() else {
                    return false;
                };
                let inputs = page.inputs.clone();
                self.state.tools.error.clear();
                stroke(self, &inputs, points);
            }
            Action::ToolClick { index, .. } => {
                let Some(Some(click)) = page.buttons.get(index as usize).cloned() else {
                    return false;
                };
                let inputs = page.inputs.clone();
                self.state.tools.error.clear();
                click(self, &inputs);
            }
            _ => return false,
        }
        true
    }

    fn confirm(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        confirm: impl Fn(&mut Chat) + Send + Sync + 'static,
    ) {
        let mut p = Page::new(title);
        p.note("请确认", detail);
        p.danger("确认", "", move |c, _| confirm(c));
        self.show_tool(p);
    }

    fn tool_open(&mut self, id: i64) {
        if self.select_room(id) {
            self.close_tools();
            self.refresh();
        } else {
            self.tool_error("无法进入会话");
        }
    }

    pub(crate) fn tool_error(&mut self, error: impl Into<String>) {
        self.state.tools.error = error.into();
    }

    fn tool_done(&mut self, notice: &str) {
        self.close_tools();
        self.refresh();
        self.state.notice = notice.into();
    }

    fn tool_mutate(&mut self, method: &'static str, params: Value, notice: &'static str) {
        self.tool_request(method, params, move |c, _| c.tool_done(notice));
    }

    fn tool_request(
        &mut self,
        method: &'static str,
        params: Value,
        success: impl FnOnce(&mut Chat, Value) + Send + Sync + 'static,
    ) {
        let (tx, result) = oneshot::channel();
        if self.submit(Command::Request(method, params, tx)) {
            self.wait_for(result, success, false);
        } else {
            self.tool_error(self.state.notice.clone());
        }
    }

    fn wait_for<T: Send + Sync + 'static>(
        &mut self,
        result: oneshot::Receiver<Result<T, String>>,
        success: impl FnOnce(&mut Chat, T) + Send + Sync + 'static,
        interactive: bool,
    ) {
        self.state.tools.busy = !interactive;
        self.tools.request = Some(Box::pin(async move {
            let value = result.await.map_err(|_| "操作中断，请重试")??;
            let apply: Completion = Box::new(move |chat| success(chat, value));
            Ok(apply)
        }));
    }

    pub(super) fn poll_tools(&mut self) -> bool {
        use std::task::{Context, Poll, Waker};
        let Some(request) = self.tools.request.as_mut() else {
            return false;
        };
        // 七种窗口的既有定时器都会调用 Chat::poll，无需把框架的唤醒句柄传给网络线程。
        let Poll::Ready(result) = request
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        else {
            return false;
        };
        self.tools.request = None;
        self.tools.upload = None;
        self.state.tools.busy = false;
        if self.refresh_login_devices() {
            return true;
        }
        if self.tools.history.len() == 1 {
            self.refresh_tool_menu();
        }
        match result {
            Ok(apply) => apply(self),
            Err(reason) => self.tool_error(reason),
        }
        true
    }
}

#[cfg(test)]
mod tests;
