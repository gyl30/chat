use super::{join::format_token, room::Event as RoomEvent, *};
use iced::widget::{column, text_editor};

const MAX_NOTICE: usize = 4096;
const DESCRIPTION: &str = "group-description";

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Title(String),
    Rename,
    Notice(text_editor::Action),
    SaveNotice,
    ClearNotice,
    AskDescription,
    Description(text_editor::Action),
    SaveDescription,
    CopyInvite,
}

impl From<Event> for Action {
    fn from(event: Event) -> Self {
        RoomEvent::Manage(event).into()
    }
}

/// 只有空白的公告等于没有公告。
fn notice_value(text: &str) -> &str {
    if text.trim().is_empty() { "" } else { text }
}

fn can_save_notice(text: &str, saved: &str) -> bool {
    notice_value(text) != saved && text.len() <= MAX_NOTICE && !text.contains('\0')
}

impl App {
    fn can_rename(&self) -> bool {
        let title = &self.people.room.title;
        self.room_ready()
            && self.manages_room()
            && valid_title(&title.text)
            && title.text != title.saved
    }

    pub(super) fn manage_update(&mut self, event: Event) -> Task<Action> {
        let can_rename = self.can_rename();
        let state = &mut self.people.room;
        let room = state.id;
        match event {
            Event::Title(title) => state.title.text = title,
            Event::Rename if can_rename => {
                let title = &self.people.room.title.text;
                let params = json!({"conversation":room,"title":title});
                return self.room_request("rename_group", params);
            }
            Event::Rename => {}
            Event::Notice(change) => state.notice.perform(change),
            Event::SaveNotice => {
                let text = state.notice.text();
                let params = json!({"conversation":room,"text":notice_value(&text)});
                return self.room_request("set_group_announcement", params);
            }
            Event::ClearNotice => {
                return self.room_request(
                    "set_group_announcement",
                    json!({"conversation":room,"text":""}),
                );
            }
            Event::AskDescription => {
                let current = string(&self.room()["description"]);
                let mut content = text_editor::Content::with_text(current);
                content.perform(text_editor::Action::SelectAll);
                self.people.room.description = content;
                let shown = self.show(Dialog::Description(room));
                return shown.chain(operation::focus(DESCRIPTION));
            }
            Event::Description(change) => state.description.perform(change),
            Event::SaveDescription => {
                let text = state.description.text();
                self.remove_dialog(&Dialog::Description(room));
                return self.room_request(
                    "set_group_description",
                    json!({"conversation":room,"text":text}),
                );
            }
            Event::CopyInvite => return iced::clipboard::write(format_token(&state.invite)),
        }
        Task::none()
    }

    pub(super) fn manage_page(&self) -> Ui<'_> {
        let kit = self.kit();
        let sizes = &kit.metrics().dialog;
        let state = &self.people.room;
        let room = state.id;
        let ready = self.room_ready();
        let when = |action: Action| ready.then_some(action);
        let request = |method, params| when(RoomEvent::Do(method, params).into());
        let mut title = kit.input("群名称", &state.title.text);
        if ready {
            title = title
                .on_input(|title| Event::Title(title).into())
                .on_submit(Event::Rename.into());
        }
        let rename = kit
            .button("保存群名", Look::Primary)
            .on_press_maybe(self.can_rename().then_some(Event::Rename.into()));
        let plain = |icon, label, action| Line {
            chevron: false,
            ..Line::new(icon, label, action)
        };
        let mut profile = column![
            kit.entry(Line::new(
                icon!("chat"),
                "编辑简介",
                when(Event::AskDescription.into())
            )),
            kit.entry(plain(
                icon!("image"),
                "更换群头像",
                when(Action::Media(media::MediaAction::Choose(Some(room))))
            )),
        ];
        if self.has_avatar(room, true) {
            profile = profile.push(kit.entry(Line {
                danger: true,
                ..plain(
                    icon!("user-minus"),
                    "清除群头像",
                    when(Action::Call("clear_avatar", json!({"conversation":room}))),
                )
            }));
        }
        let muted = self.room()["group_muted"] == true;
        let mut page = column![
            kit.section_heading("群资料"),
            row![title, rename]
                .spacing(f32::from(sizes.spacing))
                .align_y(Center),
            profile,
            kit.section_heading("群公告 · 纯文本，最多 4 KiB"),
        ]
        .extend(self.notice_editor())
        .extend(self.invite_controls())
        .push(
            kit.button("邀请、封禁与日志", Look::Plain)
                .on_press_maybe(when(RoomEvent::Show(super::room::Page::Governance).into())),
        )
        .push(kit.section_heading("成员权限"))
        .push(kit.checkbox(
            "全员禁言（仅限制普通成员）",
            muted,
            request(
                "set_group_mute",
                json!({"conversation":room,"muted":!muted}),
            ),
        ))
        .spacing(f32::from(sizes.spacing))
        .padding(f32::from(sizes.padding));
        if self.owns_room() {
            let dissolve = Action::Ask(Confirm::new(
                "解散群聊",
                "解散后所有成员将无法通过 Chat 访问这个群的聊天记录，且不能再加入。确定解散？",
                "解散群聊",
                RoomEvent::Do("dissolve_group", json!({"conversation":room})).into(),
            ));
            page = page.push(kit.entry(Line {
                danger: true,
                ..plain(icon!("logout"), "解散群聊", when(dissolve))
            }));
        }
        kit.scroll(page).width(Fill).height(Fill).into()
    }

    fn notice_editor(&self) -> [Ui<'_>; 2] {
        let kit = self.kit();
        let state = &self.people.room;
        let ready = self.room_ready();
        let height = f32::from(kit.metrics().group.announcement_edit_height);
        let editor = kit.area("暂无公告", &state.notice, height, |editor| {
            if ready {
                editor.on_action(|change| Event::Notice(change).into())
            } else {
                editor
            }
        });
        let text = state.notice.text();
        let save = kit.button("保存公告", Look::Primary).on_press_maybe(
            (ready && can_save_notice(&text, &state.saved_notice))
                .then_some(Event::SaveNotice.into()),
        );
        let save = if text.len() > MAX_NOTICE {
            kit.tooltip(save, "公告超过 4 KiB，请缩短后保存。")
        } else {
            save.into()
        };
        let mut buttons = vec![save];
        if !state.saved_notice.is_empty() {
            buttons.push(
                kit.button("清空公告", Look::PlainDanger)
                    .on_press_maybe(ready.then_some(Event::ClearNotice.into()))
                    .into(),
            );
        }
        [editor, kit.button_row(buttons)]
    }

    fn invite_controls(&self) -> [Ui<'_>; 4] {
        let kit = self.kit();
        let state = &self.people.room;
        let room = state.id;
        let ready = self.room_ready();
        let request = |method, params| {
            let action: Action = RoomEvent::Do(method, params).into();
            ready.then_some(action)
        };
        let approval = self.room()["join_approval"] == true;
        let target = json!({"conversation":room});
        let buttons = if state.invite.is_empty() {
            vec![
                kit.button("生成邀请码", Look::Plain)
                    .on_press_maybe(request("create_group_invite", target))
                    .into(),
            ]
        } else {
            vec![
                kit.button("复制邀请码", Look::Plain)
                    .on_press_maybe(ready.then_some(Event::CopyInvite.into()))
                    .into(),
                kit.button("撤销邀请码", Look::PlainDanger)
                    .on_press_maybe(request("revoke_group_invite", target))
                    .into(),
            ]
        };
        [
            kit.section_heading("邀请码"),
            kit.checkbox(
                "通过邀请码加入需要审批",
                approval,
                request(
                    "set_group_join_approval",
                    json!({"conversation":room,"required":!approval}),
                ),
            ),
            kit.read_only("尚未生成邀请码", &format_token(&state.invite))
                .into(),
            kit.button_row(buttons),
        ]
    }

    pub(super) fn description_view(&self) -> Ui<'_> {
        let kit = self.kit();
        let content = &self.people.room.description;
        let editor = kit.area("", content, 192., |editor| {
            editor
                .id(DESCRIPTION)
                .on_action(|change| Event::Description(change).into())
        });
        kit.question(
            "群简介",
            "最多 256 个字符",
            editor,
            256.,
            Event::SaveDescription.into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_notice_clears_the_saved_one() {
        assert_eq!(notice_value(" \n"), "");
        assert_eq!(notice_value(" 公告 "), " 公告 ");
        assert!(can_save_notice(" ", "旧公告"));
        assert!(!can_save_notice(" ", ""));
        assert!(!can_save_notice("旧公告", "旧公告"));
        assert!(!can_save_notice(&"长".repeat(MAX_NOTICE / 3 + 1), ""));
    }
}
