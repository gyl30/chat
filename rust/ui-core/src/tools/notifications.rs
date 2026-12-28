use super::*;
use chat_ui_media::notifications::{Conversation, Preferences};

impl Chat {
    pub(crate) fn notification_event(&mut self, event: &Event) {
        self.notices
            .observe(event, self.state.user, Some(self.state.active));
    }

    pub(crate) fn flush_notifications(&mut self) {
        // 等待完整的会话快照，避免使用旧的免打扰设置或漏掉后续分页中的会话。
        if !self.state.online || self.refreshing.is_some() {
            return;
        }
        let rooms = &self.state.rooms;
        self.notices.flush(
            |id| {
                rooms
                    .iter()
                    .find(|room| room.id == id)
                    .map(|room| Conversation {
                        title: &room.title,
                        group: room.readers == Readers::Group,
                        level: room.notification_level,
                        mute_until: room.mute_until,
                    })
            },
            true,
        );
    }

    pub(super) fn notification_settings(&mut self) {
        self.show_tool(self.notification_page());
    }

    fn notification_page(&self) -> Page {
        let preferences = self.notices.preferences();
        let mut p = Page::new("桌面通知");
        p.button(
            if preferences.enabled {
                "关闭桌面通知"
            } else {
                "开启桌面通知"
            },
            if preferences.enabled {
                "已开启 · 会话的免打扰和仅提及设置仍然生效"
            } else {
                "已关闭 · 此设备不会显示新消息通知"
            },
            move |c, _| {
                c.save_notifications(Preferences {
                    enabled: !preferences.enabled,
                    ..preferences
                })
            },
        );
        if preferences.enabled {
            p.button(
                if preferences.preview {
                    "隐藏消息预览"
                } else {
                    "显示消息预览"
                },
                if preferences.preview {
                    "通知可显示会话名称和消息内容"
                } else {
                    "通知只显示「Chat」和「收到新消息」"
                },
                move |c, _| {
                    c.save_notifications(Preferences {
                        preview: !preferences.preview,
                        ..preferences
                    })
                },
            );
        }
        if chat_ui_media::desktop::TRAY_SUPPORTED {
            let tray = self.desktop.close_to_tray();
            p.button(
                if tray {
                    "关闭窗口时退出"
                } else {
                    "关闭窗口时收至托盘"
                },
                if tray {
                    "当前收至托盘 · 托盘不可用时退出"
                } else {
                    "当前关闭窗口会退出 Chat"
                },
                move |c, _| {
                    if c.desktop.set_close_to_tray(!tray).is_ok() {
                        c.replace_tool(c.notification_page());
                    } else {
                        c.tool_error("无法保存窗口设置");
                    }
                },
            );
        }
        p.note(
            "系统通知权限",
            "若无法收到通知，请在系统设置中允许 Chat 发送通知。",
        );
        p
    }

    fn save_notifications(&mut self, preferences: Preferences) {
        let saved = self.notices.set_preferences(preferences);
        self.replace_tool(self.notification_page());
        if saved.is_err() {
            self.tool_error("无法保存通知设置，请检查配置目录权限");
        }
    }
}
