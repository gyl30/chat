use super::{Chat, Command};
use chat_client::Draft;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Drafts {
    by_room: HashMap<i64, Draft>,
    pending: HashMap<i64, Instant>,
}

impl Drafts {
    pub(super) fn remove(&mut self, id: i64) {
        self.by_room.remove(&id);
        self.pending.remove(&id);
    }

    pub(super) fn get(&self, id: i64) -> Option<&Draft> {
        self.by_room.get(&id)
    }

    pub(super) fn text(&self, id: i64) -> &str {
        self.by_room.get(&id).map_or("", |d| &d.text)
    }

    pub(super) fn edit(&mut self, id: i64, update: impl FnOnce(&mut Draft)) {
        let d = self.by_room.entry(id).or_default();
        let next = d.edited.saturating_add(1);
        update(d);
        d.conversation = id;
        d.edited = chrono::Utc::now().timestamp_millis().max(next);
        self.pending
            .insert(id, Instant::now() + Duration::from_millis(300));
    }
}

impl Chat {
    pub(super) fn sync_reply_preview(&mut self) {
        let target = self
            .drafts
            .get(self.state.active)
            .map_or(0, |draft| draft.reply_to);
        if target == 0 {
            self.state.reply_preview.clear();
            return;
        }
        self.state.reply_preview = self
            .state
            .messages
            .binary_search_by_key(&target, |m| m.id)
            .map(|i| {
                let row = &self.state.messages[i];
                let text =
                    chat_client::preview_prefix(row.summary(), 80).replace(['\n', '\r'], " ");
                format!("回复 {}：{text}", row.author)
            })
            .unwrap_or_else(|_| format!("回复消息 #{target}"));
    }

    pub(super) fn edit(&mut self, id: i64, text: String) -> bool {
        if id == 0 || id != self.state.active || !self.state.writable || text == self.state.draft {
            return false;
        }
        self.state.draft.clone_from(&text);
        self.drafts.edit(id, |draft| draft.text = text);
        true
    }

    pub(super) fn finish_caption(&mut self, sent: &Draft) {
        let id = sent.conversation;
        if self.drafts.get(id) != Some(sent) {
            return;
        }
        self.drafts.edit(id, |draft| *draft = Draft::default());
        if self.state.active == id {
            self.state.draft.clear();
            self.state.markdown = false;
            self.stop_typing();
        }
    }

    pub(super) fn save_drafts(&mut self, force: bool) {
        if self.drafts.pending.is_empty() {
            return;
        }
        let now = Instant::now();
        let due: Vec<_> = self
            .drafts
            .pending
            .iter()
            .filter_map(|(&id, &deadline)| (force || deadline <= now).then_some(id))
            .collect();
        for id in due {
            if self.submit(Command::Save(self.drafts.by_room[&id].clone())) {
                self.drafts.pending.remove(&id);
            }
        }
    }

    pub(super) fn receive_adjusted_draft(&mut self, submitted: i64, draft: Draft) {
        let id = draft.conversation;
        if self
            .drafts
            .by_room
            .get(&id)
            .is_some_and(|d| d.edited == submitted)
        {
            self.drafts.remove(id);
            self.receive_draft(draft);
        }
    }

    pub(super) fn receive_draft(&mut self, draft: Draft) {
        let id = draft.conversation;
        if id <= 0
            || self
                .drafts
                .by_room
                .get(&id)
                // 同毫秒的冲突由服务端先写入的版本决定，与本机 SQLite 一致。
                .is_some_and(|local| local.edited > draft.edited)
        {
            return;
        }
        if id == self.state.active && self.state.draft != draft.text {
            self.stop_typing();
            self.state.draft.clone_from(&draft.text);
        }
        if id == self.state.active {
            self.state.markdown = draft.markdown;
        }
        self.drafts.pending.remove(&id);
        self.drafts.by_room.insert(id, draft);
    }

    pub(super) fn send_text(&mut self, text: String) -> bool {
        let id = self.state.active;
        if id <= 0 || !self.state.writable || text.trim().is_empty() {
            return false;
        }
        self.edit(id, text);
        let draft = self.drafts.by_room[&id].clone();
        if (draft.reply_to > 0 || draft.markdown || draft.mention_all) && !self.state.online {
            return self.error("请在重连后确认草稿的发送选项");
        }
        if draft.markdown
            || draft.mention_all
            || (draft.reply_to > 0
                && !self.state.messages.iter().any(|m| {
                    m.id == draft.reply_to && m.revision != chat_client::MessageRevision::Deleted
                }))
        {
            self.stop_typing();
            self.review_draft(draft);
            return true;
        }
        self.queue_draft(draft)
    }

    pub(super) fn queue_draft(&mut self, draft: Draft) -> bool {
        let id = draft.conversation;
        let payload = draft.message();
        let edited = draft.edited.saturating_add(1);
        if !self.submit(Command::Send(payload, Some(draft))) {
            return false;
        }
        self.receive_draft(Draft {
            conversation: id,
            edited,
            ..Draft::default()
        });
        true
    }

    pub(super) fn restore_failed(&mut self, draft: Draft) {
        let id = draft.conversation;
        if self.drafts.by_room.get(&id).is_some_and(|current| {
            current.edited == draft.edited.saturating_add(1) && current.text.is_empty()
        }) {
            if id == self.state.active {
                self.state.draft.clone_from(&draft.text);
                self.state.markdown = draft.markdown;
            }
            self.drafts.edit(id, |current| *current = draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Action;

    fn editing() -> Chat {
        let mut chat = Chat::new();
        chat.state.user = 1;
        chat.state.active = 7;
        chat.state.writable = true;
        assert!(chat.edit(7, "第一条".into()));
        chat
    }

    #[test]
    fn caption_ack_preserves_more_recent_edits_and_other_rooms() {
        let mut chat = editing();
        chat.drafts.edit(7, |draft| draft.reply_to = 42);
        let sent = chat.drafts.get(7).unwrap().clone();
        chat.edit(7, "第二条".into());
        chat.edit(7, sent.text.clone());
        chat.finish_caption(&sent);
        assert_eq!(chat.state.draft, "第一条");
        let latest = chat.drafts.get(7).unwrap().clone();
        chat.set_active(8);
        chat.state.writable = true;
        chat.edit(8, "另一会话".into());
        chat.finish_caption(&latest);
        assert_eq!(chat.state.draft, "另一会话");
        assert_eq!(chat.drafts.text(7), "");
        assert_eq!(chat.drafts.get(7).unwrap().reply_to, 0);
    }

    #[test]
    fn stale_edits_cannot_cross_rooms_or_logout() {
        let mut chat = editing();
        chat.set_active(8);
        chat.state.writable = true;
        assert!(!chat.dispatch(Action::Edit {
            id: 7,
            text: "迟到的输入".into()
        }));
        assert!(chat.state.draft.is_empty());
        assert!(chat.edit(8, "另一个会话".into()));
        chat.set_active(7);
        assert_eq!(chat.state.draft, "第一条");
        chat.event(chat_client::Event::LoggedOut(String::new()));
        chat.set_active(7);
        assert!(chat.state.draft.is_empty());
    }

    #[test]
    fn clock_adjustment_accepts_followup_edits_without_replacing_newer_input() {
        for keep_typing in [false, true] {
            let mut chat = editing();
            let submitted = chat.drafts.by_room[&7].edited;
            if keep_typing {
                assert!(chat.edit(7, "继续输入".into()));
            }
            chat.event(chat_client::Event::DraftAdjusted {
                submitted,
                draft: Draft {
                    conversation: 7,
                    text: "第一条".into(),
                    edited: submitted - 100,
                    ..Draft::default()
                },
            });
            chat.event(chat_client::Event::Draft(Draft {
                conversation: 7,
                text: "另一台设备".into(),
                edited: submitted - 90,
                ..Draft::default()
            }));
            assert_eq!(
                chat.state.draft,
                if keep_typing {
                    "继续输入"
                } else {
                    "另一台设备"
                }
            );
            assert_eq!(chat.drafts.pending.contains_key(&7), keep_typing);
        }
    }

    #[test]
    fn server_resolves_same_millisecond_edits_across_rooms() {
        let mut chat = editing();
        let mut remote = chat.drafts.by_room[&7].clone();
        remote.text = "另一台设备".into();
        chat.event(chat_client::Event::Draft(remote.clone()));
        assert_eq!(chat.state.draft, remote.text);
        assert!(!chat.drafts.pending.contains_key(&7));

        assert!(chat.edit(7, "继续输入".into()));
        chat.set_active(8);
        let clear = Draft {
            conversation: 7,
            edited: chat.drafts.by_room[&7].edited,
            ..Draft::default()
        };
        chat.event(chat_client::Event::Notification(
            "draft_changed".into(),
            serde_json::json!(clear),
        ));
        chat.event(chat_client::Event::Draft(remote));
        chat.set_active(7);
        assert!(chat.state.draft.is_empty());
        assert!(!chat.drafts.pending.contains_key(&7));
    }

    #[test]
    fn failed_enqueue_restores_the_active_format_toggle() {
        let mut chat = editing();
        let mut sent = chat.drafts.by_room[&7].clone();
        sent.markdown = true;
        chat.receive_draft(Draft {
            conversation: 7,
            edited: sent.edited + 1,
            ..Draft::default()
        });
        assert!(!chat.state.markdown);
        chat.restore_failed(sent);
        assert!(chat.state.markdown);
    }

    #[test]
    fn failed_enqueue_preserves_synced_draft_options_after_switching_rooms() {
        let mut chat = editing();
        let sent = Draft {
            reply_to: 42,
            markdown: true,
            mention_all: true,
            edited: chat.drafts.by_room[&7].edited + 1,
            ..chat.drafts.by_room[&7].clone()
        };
        chat.receive_draft(sent.clone());
        chat.receive_draft(Draft {
            conversation: 7,
            edited: sent.edited + 1,
            ..Draft::default()
        });
        chat.set_active(8);
        chat.event(chat_client::Event::QueueFailed(
            sent.clone(),
            "入队失败".into(),
        ));
        assert!(chat.state.draft.is_empty());
        chat.set_active(7);
        let restored = &chat.drafts.by_room[&7];
        assert!(restored.edited > sent.edited + 1);
        assert_eq!(
            restored,
            &Draft {
                edited: restored.edited,
                ..sent
            }
        );
        assert_eq!(chat.state.draft, restored.text);
    }

    #[test]
    fn removed_conversation_discards_pending_edits() {
        let mut chat = editing();
        chat.event(chat_client::Event::Notification(
            "conversation".into(),
            serde_json::json!({"conversation": 7, "removed": true}),
        ));
        assert_eq!(chat.state.active, 0);
        assert!(!chat.drafts.pending.contains_key(&7));
        chat.set_active(7);
        assert!(chat.state.draft.is_empty());
    }

    #[test]
    fn failed_enqueue_only_restores_an_untouched_editor() {
        for continue_typing in [false, true] {
            let mut chat = editing();
            let sent = chat.drafts.by_room[&7].clone();
            let empty = Draft {
                conversation: 7,
                edited: sent.edited + 1,
                ..Draft::default()
            };
            chat.receive_draft(empty.clone());
            if continue_typing {
                assert!(chat.edit(7, "第二条".into()));
            }
            chat.event(chat_client::Event::QueueFailed(sent, "入队失败".into()));
            chat.receive_draft(empty);
            assert_eq!(
                chat.state.draft,
                if continue_typing {
                    "第二条"
                } else {
                    "第一条"
                }
            );
            assert!(chat.drafts.pending.contains_key(&7));
        }
    }

    #[test]
    fn draft_review_rechecks_changes_and_can_drop_options_without_sending() {
        let mut chat = editing();
        chat.state.online = true;
        let mut draft = chat.drafts.get(7).unwrap().clone();
        draft.markdown = true;
        draft.reply_to = 42;
        draft.mention_all = true;
        draft.edited += 1;
        chat.receive_draft(draft.clone());
        let send = Action::Send {
            text: draft.text.clone(),
        };
        assert!(chat.dispatch(send.clone()));
        let clear = |chat: &mut Chat| {
            let page = &chat.state.tools;
            let index = page
                .rows
                .iter()
                .position(|row| row.label == "移除发送选项并返回编辑")
                .unwrap();
            assert!(chat.dispatch(Action::ToolClick {
                generation: page.generation,
                index: index as i32
            }));
        };
        draft.edited += 1;
        chat.receive_draft(draft.clone());
        clear(&mut chat);
        assert!(!chat.state.tools.error.is_empty());
        assert_eq!(chat.drafts.get(7), Some(&draft));
        chat.close_tools();
        assert!(chat.dispatch(send));
        clear(&mut chat);
        assert!(chat.state.tools.title.is_empty());
        assert_eq!(chat.state.draft, draft.text);
        let plain = chat.drafts.get(7).unwrap();
        assert_eq!(plain.reply_to, 0);
        assert!(!plain.mention_all && !plain.markdown);
    }
}

#[cfg(test)]
mod round_trip;
