use super::*;

impl App {
    pub fn access(&self, id: i64) -> Access {
        Access::of(find(&self.data.conversations, id))
    }

    pub fn permits(&self, action: &Action) -> bool {
        use files::FileAction;
        use media::MediaAction;
        let room = self.timeline.id;
        match action {
            Action::Unpin {
                room: target,
                message,
            } => {
                *target == room
                    && self.can_manage_group()
                    && self.conversation()["pinned_message"]["id"] == *message
            }
            Action::Call("pin_group_message", p) => {
                p["conversation"] == room && self.can_manage_group()
            }
            Action::Post(p) => self.may_send(number(&p["conversation"])),
            Action::Retry(id) => self
                .pending
                .iter()
                .any(|job| job.id == *id && self.can_retry_pending(job)),
            Action::Remove(id) => self
                .pending
                .iter()
                .any(|job| job.id == *id && job.removable()),
            Action::Files(FileAction::Upload(files::UploadAction::Resume(id))) => self
                .files
                .uploads
                .room(*id)
                .is_some_and(|room| self.can_post_to(room)),
            Action::Files(FileAction::Pick) => self.can_post_to(room),
            Action::Files(FileAction::Paste) => self.access(room).writable(),
            Action::Media(MediaAction::Record | MediaAction::Submit) | Action::StartCapture => {
                self.can_post_to(room)
            }
            Action::Send => self.may_send(room),
            Action::Edit(_)
            | Action::InsertEmoji(_)
            | Action::Compose(_)
            | Action::Reply(_)
            | Action::Format => {
                self.access(room).writable()
                    && self.posting(self.conversation()) != chat_client::Posting::Blocked
            }
            Action::Show(Dialog::Poll) => {
                self.can_post_to(room)
                    && matches!(self.access(room), Access::Group | Access::ChannelOwner)
            }
            Action::MentionEveryone => self.can_mention_all(),
            Action::MentionAll => {
                self.can_mention_all()
                    || (self.access(room) == Access::Group
                        && self
                            .drafts
                            .get(&room)
                            .is_some_and(|draft| draft.mention_all))
            }
            Action::StartMention(_) | Action::Mention(_) => self.access(room) == Access::Group,
            Action::Call("edit_message" | "delete_message" | "set_message_reaction", p) => {
                self.access(number(&p["conversation"])).writable()
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use files::FileAction;
    use media::MediaAction;

    #[test]
    fn blocked_and_muted_rooms_cannot_receive_posts_or_forwards() {
        let mut app = App {
            connected: true,
            ..Default::default()
        };
        app.data.conversations = vec![
            json!({"id":1,"kind":"direct","user":7}),
            json!({"id":2,"kind":"group","speech_until":-1}),
            json!({"id":3,"kind":"group","group_muted":true}),
            json!({"id":4,"kind":"group","group_muted":true,"speech_role":1}),
        ];
        app.data.blocks.push(json!({"id":7}));
        for room in 1..=3 {
            app.timeline.id = room;
            assert!(!app.permits(&Action::Send));
            assert!(!app.permits(&Action::Media(MediaAction::Record)));
            assert!(!app.permits(&Action::Files(FileAction::Pick)));
            assert!(!app.permits(&Action::Post(json!({"conversation":room,"forward":12}))));
        }
        app.timeline.id = 4;
        assert!(app.permits(&Action::Send));
        app.timeline.id = 1;
        app.data.blocks.clear();
        assert!(app.permits(&Action::Send));
    }

    #[test]
    fn subscriber_can_read_forward_out_and_vote_but_cannot_compose() {
        let mut app = App {
            connected: true,
            ..Default::default()
        };
        app.timeline.id = 7;
        app.data.conversations = vec![
            json!({"id":7,"kind":"channel","speech_role":0}),
            json!({"id":8,"kind":"channel","speech_role":2}),
            json!({"id":9,"kind":"direct"}),
        ];
        for action in [
            Action::Send,
            Action::Reply(41),
            Action::InsertEmoji("😀"),
            Action::Compose("草稿".into()),
            Action::StartCapture,
            Action::Files(FileAction::Paste),
            Action::Files(FileAction::Pick),
            Action::Media(MediaAction::Record),
            Action::Show(Dialog::Poll),
            Action::Post(json!({"conversation":7,"forward":12})),
        ] {
            assert!(!app.permits(&action), "{action:?}");
            let _ = app.update(action);
        }
        assert!(app.drafts.is_empty() && app.files.strips.is_empty(7));
        assert!(app.in_chat());
        for action in [
            Action::Search(true),
            Action::Copy("公告".into()),
            Action::Files(FileAction::Download(41, None)),
            Action::Media(MediaAction::Play(41)),
            Action::Post(json!({"conversation":9,"forward":41})),
            Action::Post(json!({"conversation":8,"forward":41})),
            Action::Record(records::RecordAction::Choose(20, 1)),
        ] {
            assert!(app.permits(&action), "{action:?}")
        }
        app.timeline.id = 8;
        let _ = app.update(Action::Compose("发布内容".into()));
        assert_eq!(app.drafts[&8].text, "发布内容");
        assert!(app.permits(&Action::Show(Dialog::Poll)));
        assert!(!app.permits(&Action::MentionAll));
    }
}
