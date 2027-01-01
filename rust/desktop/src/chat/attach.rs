use super::*;
use crate::kit::{Entry, Popup, Spot, icon};
use std::time::Duration;

const OPEN_DELAY: Duration = Duration::from_millis(200);

/// 指针停在附件按钮上时自动打开菜单。
#[derive(Default)]
pub(crate) struct AttachHover {
    /// 每次进出按钮都会变化，用来作废之前的等待。
    turn: u64,
    /// 菜单关闭后，指针离开按钮之前不再自动打开。
    blocked: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum AttachAction {
    /// 指针进入按钮时带有按钮位置，离开时为空。
    Hover(Option<Spot>),
    Open(u64, Spot),
    /// 菜单打开期间指针已经移到按钮以外。
    Left,
}

pub(super) fn entries(access: Access) -> Vec<Entry> {
    let mut items = vec![
        Entry::new(
            icon!("attach"),
            "文件",
            Action::Files(files::FileAction::Pick),
        ),
        Entry::new(icon!("poll"), "投票", Action::Show(Dialog::Poll)),
    ];
    if access == Access::Group {
        items.push(Entry::new(
            icon!("reply"),
            "发起话题",
            Action::Show(Dialog::Topic(0)),
        ));
    }
    items
}

impl App {
    pub(crate) fn attach_update(&mut self, action: AttachAction) -> Task<Action> {
        match action {
            AttachAction::Hover(Some(spot)) => {
                self.attach.turn += 1;
                if self.focused && !self.attach.blocked {
                    let turn = self.attach.turn;
                    return Task::perform(
                        async { tokio::time::sleep(OPEN_DELAY).await },
                        move |()| Action::Attach(AttachAction::Open(turn, spot)),
                    );
                }
            }
            // 菜单盖住按钮时也会收到离开，此时指针其实还在按钮上。
            AttachAction::Hover(None) => {
                self.attach.turn += 1;
                self.attach.blocked = self.popup.is_some();
            }
            AttachAction::Open(turn, spot) => {
                if turn == self.attach.turn && self.popup.is_none() && self.in_chat() {
                    return Task::done(Popup::hovering(
                        spot,
                        entries(self.access(self.timeline.id)),
                    ));
                }
            }
            AttachAction::Left => self.attach.blocked = false,
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics_are_only_available_in_groups() {
        let has_topic = |access| {
            entries(access)
                .iter()
                .any(|entry| entry.label() == "发起话题")
        };
        assert!(has_topic(Access::Group));
        assert!(!has_topic(Access::ChannelOwner));
    }

    #[test]
    fn the_menu_opens_once_until_the_pointer_leaves_the_button() {
        let mut app = App {
            focused: true,
            ..App::default()
        };
        let spot = Spot {
            bounds: iced::Rectangle::default(),
            cursor: iced::Point::ORIGIN,
        };
        let hover = |app: &mut App, over: bool| {
            drop(app.attach_update(AttachAction::Hover(over.then_some(spot))));
        };
        hover(&mut app, true);
        let stale = app.attach.turn;
        hover(&mut app, false);
        let waiting = app.attach_update(AttachAction::Open(stale, spot));
        assert_eq!(waiting.units(), 0);
        hover(&mut app, true);
        let turn = app.attach.turn;
        assert_eq!(app.attach_update(AttachAction::Open(turn, spot)).units(), 1);
        let _ = app.update(Popup::hovering(spot, entries(Access::Group)));
        hover(&mut app, false);
        let _ = app.update(Action::Escape);
        assert!(app.attach_update(AttachAction::Hover(Some(spot))).units() == 0);
        hover(&mut app, false);
        assert_eq!(
            app.attach_update(AttachAction::Hover(Some(spot))).units(),
            1
        );
    }
}
