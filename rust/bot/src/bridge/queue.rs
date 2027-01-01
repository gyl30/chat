use super::{Config, State, Update};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Group {
    pub users: BTreeSet<i64>,
    pub sessions: BTreeSet<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum Origin {
    Private,
    Group { conversation: i64, sender: i64 },
}

impl Origin {
    pub fn conversation(self) -> Option<i64> {
        match self {
            Self::Private => None,
            Self::Group { conversation, .. } => Some(conversation),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Attachment {
    filename: String,
    media_type: String,
    size: u64,
    checksum: String,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum Phase {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
    Retried,
}

impl Phase {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }

    fn retryable(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Queued => "排队中",
            Self::Running => "执行中",
            Self::Completed => "已完成",
            Self::Failed => "失败或中断",
            Self::Cancelled => "已取消",
            Self::Retried => "已重新排队",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Task {
    pub source_id: i64,
    pub id: i64,
    pub origin: Origin,
    pub session: String,
    pub prompt: String,
    pub attachment: Option<Attachment>,
    pub phase: Phase,
    pub progress: Option<i64>,
}

impl Task {
    pub fn thread_key(&self) -> String {
        match self.origin {
            Origin::Private => self.session.clone(),
            Origin::Group {
                conversation,
                sender,
            } => format!("{conversation}/{sender}/{}", self.session),
        }
    }

    pub fn status(&self) -> String {
        let mut text = format!(
            "任务 #{} · {} · {}",
            self.id,
            self.session,
            self.phase.label()
        );
        if self.phase.active() {
            text += &format!(
                "\n\n[查看状态](chat-action:/status/{0})\n[取消任务](chat-action:/cancel/{0})",
                self.id
            );
        } else if self.phase.retryable() {
            text += &format!("\n\n[重试任务](chat-action:/retry/{})", self.id);
        }
        text
    }

    pub fn reply(&self, text: String) -> Reply {
        Reply {
            id: self.id,
            origin: self.origin,
            text,
            edit: self.progress,
            control: false,
            session: Some(self.session.clone()),
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Reply {
    pub id: i64,
    pub origin: Origin,
    pub text: String,
    pub edit: Option<i64>,
    pub control: bool,
    pub session: Option<String>,
}

impl Config {
    pub fn allowed(&self, origin: Origin, session: Option<&str>) -> bool {
        if session.is_some_and(|name| !self.sessions.contains_key(name)) {
            return false;
        }
        match origin {
            Origin::Private => true,
            Origin::Group {
                conversation,
                sender,
            } => self.groups.get(&conversation).is_some_and(|group| {
                group.users.contains(&sender)
                    && session.is_none_or(|name| group.sessions.contains(name))
            }),
        }
    }

    fn sessions_for(&self, origin: Origin) -> String {
        let names = self
            .sessions
            .keys()
            .filter(|name| self.allowed(origin, Some(name)))
            .cloned()
            .collect::<Vec<_>>()
            .join("、");
        let mut info = format!("可用会话：{names}");
        if self.allowed(origin, Some(&self.default)) {
            info += &format!("\n默认会话：{}", self.default);
        }
        info
    }
}

fn command(text: &str) -> Option<(&str, Option<i64>)> {
    let text = text.trim().strip_prefix('/')?;
    let (name, number) = text
        .split_once(|ch: char| ch == '/' || ch.is_whitespace())
        .map_or((text, None), |(name, n)| (name, Some(n.trim())));
    matches!(name, "status" | "cancel" | "retry")
        .then(|| (name, number.map(|s| s.parse().unwrap_or(0))))
}

const LIMIT: usize = 64;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Queue {
    pub tasks: VecDeque<Task>,
    pub outbox: VecDeque<Reply>,
}

impl Queue {
    fn control(&mut self, origin: Origin, id: i64, action: &str, target: Option<i64>) -> String {
        if action == "retry" && self.full() {
            return "任务队列已满，请稍后再试。".into();
        }
        let mut candidates = self
            .tasks
            .iter_mut()
            .rev()
            .filter(|task| task.origin == origin);
        let Some(task) = candidates.find(|task| {
            if let Some(target) = target {
                return task.id == target;
            }
            match action {
                "retry" => task.phase.retryable(),
                "cancel" => task.phase.active(),
                _ => true,
            }
        }) else {
            return "没有匹配的任务。".into();
        };
        match action {
            "cancel" if task.phase.active() => {
                task.phase = Phase::Cancelled;
                if task.progress.is_some() {
                    self.outbox.push_back(task.reply(task.status()));
                }
                task.status()
            }
            "retry" if task.phase.retryable() => {
                task.phase = Phase::Retried;
                let retry = Task {
                    id,
                    phase: Phase::Queued,
                    progress: None,
                    prompt: std::mem::take(&mut task.prompt),
                    attachment: task.attachment.take(),
                    ..task.clone()
                };
                let text = retry.status();
                self.tasks.push_back(retry);
                text
            }
            _ => task.status(),
        }
    }

    fn dispatch(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        text: &str,
        attachment: Option<Attachment>,
    ) -> Option<String> {
        if text == "/sessions" {
            return Some(config.sessions_for(origin));
        }
        if let Some((action, target)) = command(text) {
            return Some(self.control(origin, id, action, target));
        }
        let (name, prompt) = match text.strip_prefix('@') {
            Some(target) => target
                .split_once(char::is_whitespace)
                .unwrap_or((target, "")),
            None => (config.default.as_str(), text),
        };
        if !config.allowed(origin, Some(name)) {
            return Some("找不到该会话。发送 /sessions 查看可用会话。".into());
        }
        if prompt.trim().is_empty() && attachment.is_none() {
            return Some("请提供任务内容。".into());
        }
        if self.full() {
            return Some("任务队列已满，请稍后再试。".into());
        }
        self.tasks.push_back(Task {
            source_id: id,
            id,
            origin,
            session: name.to_owned(),
            prompt: prompt.to_owned(),
            attachment,
            phase: Phase::Queued,
            progress: None,
        });
        None
    }

    fn full(&self) -> bool {
        self.tasks.iter().filter(|t| t.phase.active()).count() >= LIMIT
    }

    pub fn trim(&mut self) {
        let mut discard = self
            .tasks
            .iter()
            .filter(|t| !t.phase.active())
            .count()
            .saturating_sub(LIMIT);
        self.tasks.retain(|t| {
            if t.phase.active() || discard == 0 {
                return true;
            }
            discard -= 1;
            false
        });
    }
}

impl State {
    pub(super) fn accept(&mut self, config: &Config, update: Update) {
        self.offset = update.update_id + 1;
        let id = update.update_id as i64;
        let m = update.message;
        let mut text = m.text.as_str();
        let origin = match m.conversation {
            Some(c) if c != self.bot.conversation as i64 => {
                let (Some(sender), Some(alias)) = (m.sender, m.alias) else {
                    return;
                };
                let alias = alias.trim_start_matches('@');
                if let Some((prefix, rest)) = text
                    .strip_prefix('@')
                    .and_then(|s| s.split_at_checked(alias.len()))
                    && prefix.eq_ignore_ascii_case(alias)
                    && (rest.is_empty() || rest.starts_with(char::is_whitespace))
                {
                    text = rest.trim_start();
                }
                Origin::Group {
                    conversation: c,
                    sender,
                }
            }
            None if config.extended() => return,
            _ => Origin::Private,
        };
        if !config.allowed(origin, None) {
            return;
        }
        if let Some(text) = self.queue.dispatch(config, origin, id, text, m.attachment) {
            self.queue.outbox.push_back(Reply {
                id,
                origin,
                text,
                edit: None,
                control: true,
                session: None,
            });
        }
        self.queue.trim();
    }
}
