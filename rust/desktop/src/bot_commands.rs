use super::*;

const COMMANDS: &str = include_str!("../../../common/bot_commands.tsv");

#[derive(Debug, PartialEq)]
pub(super) struct Suggestion {
    pub command: &'static str,
    pub hint: &'static str,
    pub text: String,
}

fn single_target(prefix: &str) -> bool {
    prefix
        .strip_prefix('@')
        .and_then(|s| s.strip_suffix(' '))
        .is_some_and(|name| {
            !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
}

fn matches(text: &str, direct: bool) -> Vec<Suggestion> {
    let Some((prefix, partial)) = text.rsplit_once('/') else {
        return Vec::new();
    };
    if !partial.bytes().all(|c| c.is_ascii_lowercase()) {
        return Vec::new();
    }
    COMMANDS
        .lines()
        .filter_map(|line| {
            let (command, fields) = line.split_once('\t')?;
            let (hint, scope) = fields.split_once('\t')?;
            let allowed = match scope {
                "all" => true,
                "private" => direct,
                "group" => !direct && single_target(prefix),
                "multi" => !direct && prefix.matches('@').count() > 1,
                _ => false,
            };
            if !allowed || !command[1..].starts_with(partial) {
                return None;
            }
            Some(Suggestion {
                command,
                hint,
                text: format!("{prefix}{command} "),
            })
        })
        .collect()
}

impl App {
    pub(super) fn bot_chat(&self) -> bool {
        self.access(self.timeline.id) == Access::Direct
            && string(&self.conversation()["username"]).starts_with("bot@")
    }

    pub(super) fn bot_commands(&self) -> Vec<Suggestion> {
        let Some(draft) = self.drafts.get(&self.timeline.id) else {
            return Vec::new();
        };
        let text = draft.text.as_str();
        let Some((prefix, _)) = text.split_once('/') else {
            return Vec::new();
        };
        let direct = self.bot_chat();
        if text.len() > 1024
            || !self.can_post_to(self.timeline.id)
            || text.matches('/').count() != 1
        {
            return Vec::new();
        }
        if direct && !prefix.is_empty() || !direct && !self.group_bot_prefix(prefix, draft.reply_to)
        {
            return Vec::new();
        }
        matches(text, direct)
    }

    fn group_bot_prefix(&self, prefix: &str, reply_to: i64) -> bool {
        if self.access(self.timeline.id) != Access::Group {
            return false;
        }
        let mut bots = self.data.members.iter().filter_map(|member| {
            let alias = string(&member["username"]).strip_prefix("bot@")?;
            Some((alias, &member["id"]))
        });
        if prefix.is_empty() {
            return reply_to > 0
                && bots.any(|(_, id)| &find(&self.timeline.messages, reply_to)["from"] == id);
        }
        prefix.starts_with('@')
            && prefix.ends_with(' ')
            && prefix
                .split([' ', ',', '，', '、', ':', '：'])
                .filter(|s| !s.is_empty())
                .all(|word| {
                    word.strip_prefix('@').is_some_and(|alias| {
                        bots.clone()
                            .any(|(name, _)| alias.eq_ignore_ascii_case(name))
                    })
                })
    }

    pub(super) fn complete_command(&mut self, text: String) -> Task<Action> {
        if self.bot_commands().iter().any(|item| item.text == text) {
            self.load_editor(&text);
            self.change_draft(Action::Compose(text));
            return operation::focus("compose");
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_keeps_the_mention_and_reserves_approvals_for_private_chats() {
        assert_eq!(matches("@Build_1 /ca", false)[0].text, "@Build_1 /cancel ");
        assert!(matches("@Build_1 /ap", false).is_empty());
        assert_eq!(matches("/ap", true)[0].text, "/approve ");
        assert!(matches("/approve 45", true).is_empty());
        assert_eq!(matches("/mer", true)[0].text, "/merge ");
        assert!(matches("@A /mer", false).is_empty());
        assert_eq!(matches("@A /pau", false)[0].text, "@A /pause ");
        assert_eq!(matches("@A /res", false)[0].text, "@A /resume ");
        assert!(matches("/su", true).is_empty());
        assert!(matches("/ta", false).is_empty());
        assert_eq!(matches("@A /su", false)[0].text, "@A /summary ");
        assert_eq!(matches("@A @B /st", false)[0].text, "@A @B /status ");
        assert!(matches("@A @B /su", false).is_empty());
        assert_eq!(matches("/in", true)[0].text, "/inbox ");
        assert_eq!(
            matches("@Build_1 /hand", false)[0].text,
            "@Build_1 /handoff "
        );
    }
}
