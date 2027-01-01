use super::*;

const COMMANDS: &str = include_str!("../../../common/bot_commands.tsv");

#[derive(Debug, PartialEq)]
pub(super) struct Suggestion {
    pub command: &'static str,
    pub hint: &'static str,
    pub text: String,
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
            if (!direct && scope != "all") || !command[1..].starts_with(partial) {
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
        if text.len() > 48 || !text.contains('/') || !self.can_post_to(self.timeline.id) {
            return Vec::new();
        }
        let direct = self.bot_chat();
        let in_scope = if direct {
            text.starts_with('/')
        } else if self.access(self.timeline.id) == Access::Group {
            let alias = text
                .strip_prefix('@')
                .and_then(|s| s.split_once(' '))
                .and_then(|(alias, rest)| rest.starts_with('/').then_some(alias));
            self.data.members.iter().any(|member| {
                let Some(name) = string(&member["username"]).strip_prefix("bot@") else {
                    return false;
                };
                alias.is_some_and(|s| s.eq_ignore_ascii_case(name))
                    || (text.starts_with('/')
                        && draft.reply_to > 0
                        && find(&self.timeline.messages, draft.reply_to)["from"] == member["id"])
            })
        } else {
            false
        };
        if !in_scope || text.matches('/').count() != 1 {
            return Vec::new();
        }
        matches(text, direct)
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
        assert_eq!(matches("/", true).len(), COMMANDS.lines().count());
        assert_eq!(matches("/in", true)[0].text, "/inbox ");
        assert_eq!(
            matches("@Build_1 /hand", false)[0].text,
            "@Build_1 /handoff "
        );
    }
}
