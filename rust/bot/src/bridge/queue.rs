mod commands;

use super::{Config, State, Update};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, VecDeque},
    time::SystemTime,
};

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
    PendingApproval,
    Approved,
    Rejected,
    Queued,
    Running,
    WaitingReply,
    Completed,
    Failed,
    TimedOut,
    Cancelled,
    Retried,
}

impl Phase {
    fn active(self) -> bool {
        matches!(
            self,
            Self::PendingApproval
                | Self::Approved
                | Self::Queued
                | Self::Running
                | Self::WaitingReply
        )
    }

    fn retryable(self) -> bool {
        matches!(self, Self::Failed | Self::TimedOut | Self::Cancelled)
    }

    fn label(self) -> &'static str {
        match self {
            Self::PendingApproval => "待审批",
            Self::Approved => "已批准，排队中",
            Self::Rejected => "已拒绝",
            Self::Queued => "排队中",
            Self::Running => "执行中",
            Self::WaitingReply => "等我回复",
            Self::Completed => "已完成",
            Self::TimedOut => "已超时",
            Self::Failed => "失败或中断",
            Self::Cancelled => "已取消",
            Self::Retried => "已重新排队",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Task {
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub topic: Option<i64>,
    #[serde(default)]
    pub parent: Option<i64>,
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
    pub fn transition(&mut self, phase: Phase) {
        self.phase = phase;
        eprintln!(
            "{}",
            serde_json::json!({
                "event":"bridge_task",
                "timestamp_ms":SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis(),
                "task_id":self.id,
                "source_id":self.source_id,
                "phase":phase,
            })
        );
    }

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
        if let Some(parent) = self.parent {
            text += &format!(" · 接续 #{parent}");
        }
        if self.closed {
            return format!("{text} · 已关闭，发送 `/reopen {}` 重开。", self.id);
        }
        if self.phase == Phase::WaitingReply {
            text += &format!("\n\n发送 `/continue {} 回复内容` 继续。", self.id);
        }
        if self.phase == Phase::PendingApproval && self.origin == Origin::Private {
            text += &self.approval_actions();
        }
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

    fn approval_actions(&self) -> String {
        format!(
            "\n\n[批准执行](chat-action:/approve/{0})\n[拒绝执行](chat-action:/reject/{0})\n\n也可发送 `/approve {0}` 或 `/reject {0}`。",
            self.id
        )
    }

    pub fn request_approval(&mut self, outbox: &mut VecDeque<Reply>) {
        self.transition(Phase::PendingApproval);
        if let Origin::Group {
            conversation,
            sender,
        } = self.origin
        {
            let text = format!(
                "任务 #{} · {} · 待审批\n\n请先核对群 {} 内用户 {} 的原消息 #{}。{}",
                self.id,
                self.session,
                conversation,
                sender,
                self.source_id,
                self.approval_actions()
            );
            outbox.push_back(Reply {
                kind: ReplyKind::OwnerApproval,
                ..self.reply(text)
            });
        }
        outbox.push_back(Reply {
            kind: ReplyKind::Pending,
            ..self.reply(self.status())
        });
    }

    pub fn reply(&self, text: String) -> Reply {
        Reply {
            id: self.id,
            origin: self.origin,
            text,
            edit: self.progress,
            kind: ReplyKind::Answer,
            session: Some(self.session.clone()),
        }
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum ReplyKind {
    Answer,
    Control,
    OwnerApproval,
    Pending,
}

fn reply_kind<'de, D: serde::Deserializer<'de>>(input: D) -> Result<ReplyKind, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Kind(ReplyKind),
        Control(bool),
    }
    Ok(match Stored::deserialize(input)? {
        Stored::Kind(kind) => kind,
        Stored::Control(true) => ReplyKind::Control,
        Stored::Control(false) => ReplyKind::Answer,
    })
}

#[derive(Deserialize, Serialize)]
pub(super) struct Reply {
    pub id: i64,
    pub origin: Origin,
    pub text: String,
    pub edit: Option<i64>,
    #[serde(alias = "control", deserialize_with = "reply_kind")]
    pub kind: ReplyKind,
    pub session: Option<String>,
}

impl Config {
    fn resolve<'a>(&'a self, name: &'a str) -> &'a str {
        self.roles.get(name).map_or(name, String::as_str)
    }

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
        for (role, session) in &self.roles {
            if self.allowed(origin, Some(session)) {
                info += &format!("\n@{role} → {session}");
            }
        }
        if self.allowed(origin, Some(&self.default)) {
            info += &format!("\n默认会话：{}", self.default);
        }
        info
    }
}

const LIMIT: usize = 64;

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Queue {
    pub tasks: VecDeque<Task>,
    pub outbox: VecDeque<Reply>,
}

impl Queue {
    pub fn snapshot(&self) -> Vec<serde_json::Value> {
        self.tasks
            .iter()
            .filter(|t| !t.closed && t.phase != Phase::Retried)
            .map(|t| serde_json::json!({"id":t.id,"session":t.session,"phase":t.phase}))
            .collect()
    }

    fn enqueue(&mut self, config: &Config, mut task: Task) -> Option<String> {
        let mut reply = None;
        if config.sessions[&task.session].requires_approval() {
            task.request_approval(&mut self.outbox);
        } else if task.source_id != task.id {
            reply = Some(task.status());
        }
        self.tasks.push_back(task);
        reply
    }

    fn dispatch(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        text: &str,
        attachment: Option<Attachment>,
    ) -> Option<String> {
        if let Some((action, args)) = commands::follow_up(text) {
            return self.follow_up(config, origin, id, action, args, attachment);
        }
        if let Some((action, target)) = commands::command(text) {
            return self.control(config, origin, id, action, target);
        }
        let (name, prompt) = match text.strip_prefix('@') {
            Some(target) => target
                .split_once(char::is_whitespace)
                .unwrap_or((target, "")),
            None => (config.default.as_str(), text),
        };
        let name = config.resolve(name);
        if !config.allowed(origin, Some(name)) {
            return Some("找不到该会话。发送 /sessions 查看可用会话。".into());
        }
        if prompt.trim().is_empty() && attachment.is_none() {
            return Some("请提供任务内容。".into());
        }
        if self.full() {
            return Some("任务队列已满，请稍后再试。".into());
        }
        self.enqueue(
            config,
            Task {
                closed: false,
                topic: None,
                parent: None,
                source_id: id,
                id,
                origin,
                session: name.to_owned(),
                prompt: prompt.to_owned(),
                attachment,
                phase: Phase::Queued,
                progress: None,
            },
        )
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
                kind: ReplyKind::Control,
                session: None,
            });
        }
        self.queue.trim();
    }
}
