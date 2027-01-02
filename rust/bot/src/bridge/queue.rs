mod commands;
mod contexts;
pub(super) mod routing;

use super::{Config, Incoming, State, Update};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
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
    Paused,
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
                | Self::Paused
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
            Self::Paused => "已暂停",
            Self::Cancelled => "已取消",
            Self::Retried => "已重新排队",
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum Job {
    #[default]
    Chat,
    Build,
    Merge(i64),
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Task {
    #[serde(default)]
    pub job: Job,
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub context: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collect: Option<routing::Collection>,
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
    pub fn merge_id(&self) -> Option<i64> {
        match self.job {
            Job::Merge(id) => Some(id),
            _ => None,
        }
    }

    fn merging_now(&self) -> bool {
        self.merge_id().is_some() && self.phase == Phase::Running
    }

    fn can_pause(&self) -> bool {
        self.job == Job::Build
            && matches!(self.phase, Phase::Queued | Phase::Approved | Phase::Running)
    }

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
        let key = match self.origin {
            Origin::Private => self.session.clone(),
            Origin::Group {
                conversation,
                sender,
            } => format!("{conversation}/{sender}/{}", self.session),
        };
        key + &self.context
    }

    pub fn status(&self) -> String {
        let mut text = format!(
            "任务 #{} · {} · {}",
            self.id,
            self.session,
            if self.collect.is_some() && self.phase == Phase::Queued {
                "等待汇总"
            } else {
                self.phase.label()
            }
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
        if self.job == Job::Build {
            let id = self.id;
            match self.phase {
                _ if self.can_pause() => {
                    text += &format!("\n\n[暂停任务](chat-action:/pause/{id})");
                }
                Phase::Paused => text += &format!("\n\n[恢复任务](chat-action:/resume/{id})"),
                Phase::WaitingReply if self.origin == Origin::Private => {
                    text += &format!("\n\n[确认合并](chat-action:/merge/{id})");
                }
                Phase::WaitingReply => {
                    text += &format!("\n\n请 Bot 所有者核对交付内容后在私聊发送 `/merge {id}`。");
                }
                _ => {}
            }
        }
        if self.phase == Phase::PendingApproval && self.origin == Origin::Private {
            text += &self.approval_actions();
        }
        if self.phase.active() {
            text += &format!("\n\n[查看状态](chat-action:/status/{})", self.id);
            if !self.merging_now() {
                text += &format!("\n[取消任务](chat-action:/cancel/{})", self.id);
            }
        } else if self.phase.retryable() {
            if let Some(target) = self.merge_id() {
                text += &format!("\n\n[重新确认合并](chat-action:/merge/{target})");
            } else {
                text += &format!("\n\n[重试任务](chat-action:/retry/{})", self.id);
            }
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
            batch: self.batch,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<i64>,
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
    #[serde(default)]
    contexts: BTreeMap<String, contexts::Contexts>,
    pub tasks: VecDeque<Task>,
    pub outbox: VecDeque<Reply>,
}

impl Queue {
    pub fn snapshot(&self) -> Vec<serde_json::Value> {
        self.tasks
            .iter()
            .filter(|t| !t.closed && t.phase != Phase::Retried)
            .map(|t| serde_json::json!({"id":t.batch.unwrap_or(t.id),"session":t.session,"phase":t.phase}))
            .collect()
    }

    fn enqueue(&mut self, config: &Config, mut task: Task) -> Option<String> {
        let mut reply = None;
        let session = &config.sessions[&task.session];
        if session.runner() && task.job == Job::Chat {
            task.job = Job::Build;
        }
        if session.requires_approval() {
            task.request_approval(&mut self.outbox);
        } else if task.source_id != task.id && !(session.runner() && session.streams()) {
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
        message: &mut Incoming,
    ) -> Option<String> {
        let attachment = message.attachment.take();
        if let Some((action, args)) = commands::follow_up(text) {
            return self.follow_up(config, origin, id, action, args, attachment);
        }
        if let Some((action, target)) = commands::command(text) {
            return self.control(config, origin, id, action, target);
        }
        let route = match routing::route(config, origin, text, message) {
            Ok(route) => route,
            Err(error) => return Some(error.to_string()),
        };
        if route.prompt.trim().is_empty() && attachment.is_none() {
            return Some("请提供任务内容。".into());
        }
        if self.full() {
            return Some("任务队列已满，请稍后再试。".into());
        }
        self.enqueue(
            config,
            Task {
                job: Job::Chat,
                retry: false,
                context: self
                    .contexts
                    .get(&origin.scope())
                    .and_then(contexts::Contexts::current)
                    .cloned()
                    .unwrap_or_default(),
                closed: false,
                collect: route.collect,
                batch: text.starts_with("/auto ").then_some(id),
                topic: route.parent,
                parent: route.parent,
                source_id: id,
                id,
                origin,
                session: route.session,
                prompt: route.prompt,
                attachment,
                phase: Phase::Queued,
                progress: None,
            },
        )
    }

    fn full(&self) -> bool {
        self.tasks
            .iter()
            .filter(|t| t.phase.active() && t.merge_id().is_none())
            .count()
            >= LIMIT
    }

    pub fn trim(&mut self) {
        let mut discard = self
            .tasks
            .iter()
            .filter(|t| !t.phase.active())
            .count()
            .saturating_sub(LIMIT)
            .max(self.tasks.len().saturating_sub(2 * LIMIT));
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
        let mut m = update.message;
        let body = std::mem::take(&mut m.text);
        let mut text = body.as_str();
        let origin = match m.conversation {
            Some(c) if c != self.bot.conversation as i64 => {
                let (Some(sender), Some(alias)) = (m.sender, m.alias.as_deref()) else {
                    return;
                };
                let alias = alias.trim_start_matches('@');
                text = routing::addressed(text, alias, &m.mentions);
                if text.starts_with("/auto ")
                    && !m
                        .mentions
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(alias))
                {
                    return;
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
        if let Some(text) = self
            .context_command(origin, id, text)
            .or_else(|| self.queue.dispatch(config, origin, id, text, &mut m))
        {
            self.queue.outbox.push_back(Reply {
                batch: None,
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
