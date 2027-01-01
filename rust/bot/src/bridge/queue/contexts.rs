use super::{Origin, State, Task};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Contexts {
    selected: String,
    names: BTreeMap<String, String>,
}

impl Origin {
    pub(super) fn scope(self) -> String {
        match self {
            Self::Private => "private".into(),
            Self::Group {
                conversation,
                sender,
            } => format!("{conversation}/{sender}"),
        }
    }
}

impl State {
    pub(super) fn context_command(
        &mut self,
        origin: Origin,
        id: i64,
        text: &str,
    ) -> Option<String> {
        let (cmd, name) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        if !matches!(cmd, "/new" | "/switch" | "/contexts" | "/forget") {
            return None;
        }
        let name = name.trim();
        let contexts = self.queue.contexts.entry(origin.scope()).or_default();
        if cmd == "/contexts" {
            let mut names = vec!["main".to_owned()];
            names.extend(contexts.names.keys().cloned());
            let current = if contexts.selected.is_empty() {
                "main"
            } else {
                &contexts.selected
            };
            return Some(format!(
                "当前上下文：{current}\n\n可用上下文：{}",
                names.join("、")
            ));
        }
        if name.is_empty()
            || name.chars().count() > 32
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        {
            return Some(format!(
                "用法 `{cmd} 名称`，名称限 1 到 32 个字母、汉字、数字、下划线或短横线。"
            ));
        }
        let exists = contexts.names.contains_key(name) || name == "main";
        match cmd {
            "/new" if exists => return Some("上下文已存在，请使用 /switch 切换。".into()),
            "/new" if contexts.names.len() >= 32 => {
                return Some("上下文已满，请先 /forget 清理不用的上下文。".into());
            }
            "/new" => {
                contexts.names.insert(name.into(), format!("/ctx/{id}"));
            }
            _ if !exists => return Some("未找到上下文，请用 /contexts 查看。".into()),
            "/forget" if name == "main" => {
                return Some("请保留 main，使用 /new 开始新上下文。".into());
            }
            "/forget" => {
                let suffix = &contexts.names[name];
                if self
                    .queue
                    .tasks
                    .iter()
                    .any(|t| t.origin == origin && t.context == *suffix && t.phase.active())
                {
                    return Some("该上下文仍有未结束的任务，请先完成或取消。".into());
                }
                self.threads.retain(|key, _| !key.ends_with(suffix));
                contexts.names.remove(name);
                if contexts.selected == name {
                    contexts.selected.clear();
                }
                return Some(format!(
                    "已移除上下文 {name} 的本地关联。聊天记录和模型端历史仍保留。"
                ));
            }
            _ => {}
        }
        contexts.selected = if name == "main" {
            String::new()
        } else {
            name.into()
        };
        Some(format!("已切换到上下文 {name}。"))
    }
}

impl Task {
    pub(super) fn forgotten(&self, contexts: &BTreeMap<String, Contexts>) -> bool {
        !self.context.is_empty()
            && !contexts
                .get(&self.origin.scope())
                .is_some_and(|c| c.names.values().any(|suffix| suffix == &self.context))
    }
}

impl Contexts {
    pub(super) fn current(&self) -> Option<&String> {
        self.names.get(&self.selected)
    }
}
