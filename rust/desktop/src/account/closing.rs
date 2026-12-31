//! 退出登录和关闭程序。
use super::*;

#[derive(Clone, Debug)]
pub enum Event {
    AskLogout,
    Logout,
    Quit,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        AccountAction::Closing(event).into()
    }
}

impl App {
    pub(super) fn closing_update(&mut self, event: Event) -> Task<Action> {
        match event {
            Event::AskLogout => {
                let saving = if self.account.saving > 0 {
                    "正在保存一条消息。"
                } else {
                    ""
                };
                self.push_dialog(Dialog::Confirm(Confirm::new(
                    "退出登录",
                    format!("{saving}退出当前账号？应用会返回登录页。"),
                    "退出登录",
                    Event::Logout.into(),
                )));
                Task::none()
            }
            Event::Logout => {
                self.stop_typing();
                let task = self.handle(Action::FlushDraft);
                self.submit(Command::Logout);
                task
            }
            Event::Quit => iced::exit(),
        }
    }

    /// 关闭窗口：收进托盘，或者退出程序。
    pub(crate) fn close_window(&mut self) -> Task<Action> {
        if self.desktop.hide_on_close() {
            self.close_from(&Dialog::Settings);
            return self.with_window(|id| iced::window::set_mode(id, iced::window::Mode::Hidden));
        }
        self.quit()
    }

    /// 还有消息没有写入本地发件箱时先确认。
    pub(crate) fn quit(&mut self) -> Task<Action> {
        if self.user == 0 || self.account.saving == 0 {
            return iced::exit();
        }
        self.push_dialog(Dialog::Confirm(Confirm::new(
            "退出 Chat",
            "正在保存一条消息，仍要退出？",
            "退出",
            Event::Quit.into(),
        )));
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_asks_only_while_a_message_is_being_saved() {
        let mut app = App {
            user: 1,
            ..App::default()
        };
        app.account.saving = 1;
        let _ = app.close_window();
        assert!(matches!(app.dialog(), Some(Dialog::Confirm(c)) if c.title == "退出 Chat"));
        let _ = app.update(Action::Close);
        let _ = app.account_event(&chat_client::Event::Queued(Draft::default()));
        let _ = app.close_window();
        assert!(app.in_chat());
    }
}
