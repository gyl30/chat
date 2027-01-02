use super::{Config, Job, Origin, Phase, Queue, Task};

const HELP: &str = "发送任务到默认会话，或用 `@会话名 任务内容` 指定会话。\n\n/inbox 查看收件箱\n/continue ID 回复内容\n/handoff ID @会话 交接说明\n/close ID 关闭话题\n/reopen ID 重开话题\n/role 会话名 任务内容\n/new 名称 新建上下文\n/switch 名称 切换上下文\n/contexts 列出上下文\n/forget 名称 移除本地关联\n/sessions 查看会话\n/health 查看运行状态\n/status [ID] 查看任务\n/cancel [ID] 取消任务\n/retry [ID] 重试任务\n/help 查看帮助";

pub(super) fn command(text: &str) -> Option<(&str, Option<i64>)> {
    let text = text.trim().strip_prefix('/')?;
    let (name, number) = text
        .split_once(|ch: char| ch == '/' || ch.is_whitespace())
        .map_or((text, None), |(name, n)| (name, Some(n.trim())));
    matches!(
        name,
        "inbox"
            | "close"
            | "reopen"
            | "status"
            | "cancel"
            | "retry"
            | "pause"
            | "resume"
            | "merge"
            | "help"
            | "sessions"
            | "health"
            | "approve"
            | "reject"
    )
    .then(|| (name, number.map(|s| s.parse().unwrap_or(0))))
}

pub(super) fn follow_up(text: &str) -> Option<(&str, &str)> {
    let text = text.trim().strip_prefix('/')?;
    let (action, args) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    matches!(action, "continue" | "handoff").then_some((action, args.trim_start()))
}

impl Queue {
    pub(super) fn follow_up(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        action: &str,
        args: &str,
        attachment: Option<super::Attachment>,
    ) -> Option<String> {
        let (target, args) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let target = target.parse().ok();
        let merging = self.merging(target);
        let full = self.full();
        let Some(task) = self
            .tasks
            .iter_mut()
            .find(|t| t.origin == origin && Some(t.id) == target && !t.closed)
        else {
            return Some("没有匹配的开放任务。".into());
        };
        if merging {
            return Some("正在处理合并，请稍后再试。".into());
        }
        if task.phase.active() && task.phase != Phase::WaitingReply {
            return Some(task.status());
        }
        let (session, prompt) = if action == "handoff" {
            let Some((name, brief)) = args
                .trim_start()
                .strip_prefix('@')
                .and_then(|s| s.split_once(char::is_whitespace))
            else {
                return Some("用法 `/handoff ID @会话 交接说明`。".into());
            };
            (config.resolve(name), brief)
        } else {
            (task.session.as_str(), args)
        };
        if !config.allowed(origin, Some(session)) || prompt.trim().is_empty() {
            return Some("请指定获准的会话并填写任务内容。".into());
        }
        if task.forgotten(&self.contexts) {
            return Some("该上下文已移除，请重新发起任务。".into());
        }
        if task.phase != Phase::WaitingReply && full {
            return Some("任务队列已满，请稍后再试。".into());
        }
        let next = Task {
            job: Job::Chat,
            retry: false,
            batch: task.batch.filter(|_| task.phase == Phase::WaitingReply),
            context: task.context.clone(),
            collect: None,
            id,
            source_id: id,
            topic: Some(task.topic.unwrap_or(task.id)),
            parent: Some(task.id),
            closed: false,
            origin,
            session: session.into(),
            prompt: prompt.trim().into(),
            phase: Phase::Queued,
            progress: None,
            attachment,
        };
        if task.phase == Phase::WaitingReply {
            task.transition(if task.batch.is_some() {
                Phase::Retried
            } else {
                Phase::Completed
            });
            task.prompt.clear();
            task.attachment = None;
        }
        self.enqueue(config, next)
    }

    fn inbox(&self, origin: Origin) -> String {
        let mut text = String::from("Agent 收件箱");
        let mut count = 0;
        for t in self.tasks.iter().rev().filter(|t| {
            !t.closed
                && t.phase != Phase::Retried
                && (origin == Origin::Private || origin == t.origin)
        }) {
            count += 1;
            text += &format!("\n\n#{} · {} · {}", t.id, t.session, t.phase.label());
            if let Origin::Group {
                conversation,
                sender,
            } = t.origin
            {
                text += &format!(" · 群 {conversation} · 用户 {sender}");
            }
            if origin == Origin::Private && t.phase == Phase::PendingApproval {
                text += &t.approval_actions();
            } else if origin == Origin::Private
                && t.job == Job::Build
                && t.phase == Phase::WaitingReply
            {
                text += &format!("\n[确认合并](chat-action:/merge/{})", t.id);
            } else if t.origin == origin {
                text += &format!("\n[查看状态](chat-action:/status/{})", t.id);
            }
        }
        if count == 0 {
            text += " · 暂无任务";
        }
        text
    }

    fn set_closed(&mut self, origin: Origin, target: Option<i64>, closed: bool) -> String {
        let Some(task) = self
            .tasks
            .iter()
            .find(|t| t.origin == origin && Some(t.id) == target)
        else {
            return "请指定本会话中的任务号。".into();
        };
        let topic = task.topic.unwrap_or(task.id);
        let same = |t: &Task| t.origin == origin && t.topic.unwrap_or(t.id) == topic;
        if closed && self.tasks.iter().any(|t| same(t) && t.phase.active()) {
            return "请先完成或取消话题中的任务。".into();
        }
        for task in self.tasks.iter_mut().filter(|t| same(t)) {
            task.closed = closed;
        }
        format!(
            "话题 #{topic} · {}",
            if closed { "已关闭" } else { "已重开" }
        )
    }

    fn health(&self, origin: Origin) -> String {
        let mut pending = Vec::new();
        let mut queued = 0;
        let mut running = 0;
        let mut failed = 0;
        for task in &self.tasks {
            if task.closed || (origin != Origin::Private && task.origin != origin) {
                continue;
            }
            match task.phase {
                Phase::PendingApproval => pending.push(format!("#{}", task.id)),
                Phase::Queued | Phase::Approved => queued += 1,
                Phase::Running => running += 1,
                Phase::Failed | Phase::TimedOut => failed += 1,
                _ => {}
            }
        }
        let scope = if origin == Origin::Private {
            "全部任务"
        } else {
            "你在本群的任务"
        };
        let mut text = format!(
            "桥接运行中 · {scope}\n\n待审批 {} · 排队 {queued} · 执行中 {running} · 近期失败 {failed}",
            pending.len()
        );
        if !pending.is_empty() {
            text += &format!("\n\n待审批任务 {}", pending.join("、"));
        }
        text
    }

    fn decide(&mut self, origin: Origin, action: &str, target: Option<i64>) -> String {
        if origin != Origin::Private {
            return "只有 Bot 所有者能在私聊中审批任务。".into();
        }
        let Some(id) = target.filter(|id| *id > 0) else {
            return format!("请指定任务号，例如 `/{action} 123`。");
        };
        let Some(task) = self
            .tasks
            .iter_mut()
            .find(|t| t.id == id && t.phase == Phase::PendingApproval)
        else {
            return "没有匹配的待审批任务。".into();
        };
        if action == "approve" {
            task.transition(Phase::Approved);
        } else {
            task.transition(Phase::Rejected);
            task.prompt.clear();
            task.attachment = None;
            if task.origin != Origin::Private {
                self.outbox.push_back(task.reply(task.status()));
            }
        }
        format!(
            "任务 #{} · {} · {}",
            task.id,
            task.session,
            task.phase.label()
        )
    }

    fn merging(&self, target: Option<i64>) -> bool {
        target.is_some()
            && self
                .tasks
                .iter()
                .any(|t| t.merge_id() == target && t.phase.active())
    }

    fn merge(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        target: Option<i64>,
    ) -> Option<String> {
        if origin != Origin::Private {
            return Some("只有 Bot 所有者能在私聊中确认合并。".into());
        }
        let Some(task) = self.tasks.iter().find(|t| {
            Some(t.id) == target
                && t.job == Job::Build
                && t.phase == Phase::WaitingReply
                && !t.closed
        }) else {
            return Some("请指定等待确认的开发任务号。".into());
        };
        if self.merging(target) {
            return Some("正在处理合并，请勿重复提交。".into());
        }
        self.enqueue(
            config,
            Task {
                job: Job::Merge(task.id),
                retry: false,
                context: String::new(),
                session: task.session.clone(),
                id,
                source_id: id,
                origin,
                prompt: String::new(),
                batch: None,
                collect: None,
                closed: false,
                topic: None,
                parent: None,
                attachment: None,
                phase: Phase::Queued,
                progress: None,
            },
        )
    }

    pub(super) fn control(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        action: &str,
        target: Option<i64>,
    ) -> Option<String> {
        match action {
            "inbox" => return Some(self.inbox(origin)),
            "close" | "reopen" => return Some(self.set_closed(origin, target, action == "close")),
            "sessions" => return Some(config.sessions_for(origin)),
            "health" => return Some(self.health(origin)),
            "help" => {
                let mut text = HELP.to_owned();
                if config
                    .sessions
                    .iter()
                    .any(|(name, session)| session.runner() && config.allowed(origin, Some(name)))
                {
                    text += "\n/pause ID 暂停开发任务\n/resume ID 从检查点恢复";
                    if origin == Origin::Private {
                        text += "\n/merge ID 确认合并已验收的交付";
                    }
                }
                if origin == Origin::Private {
                    text += "\n/approve ID 批准任务\n/reject ID 拒绝任务";
                } else {
                    text += "\n群内可同时 @多个机器人。回复原任务并点名一个机器人，使用 /summary 汇总或 /takeover 交接说明。\n自动汇总：@甲 @乙 @lead /auto lead 任务（替换为群别名）。";
                }
                return Some(text);
            }
            "approve" | "reject" => return Some(self.decide(origin, action, target)),
            "retry" if self.full() => return Some("任务队列已满，请稍后再试。".into()),
            "merge" => return self.merge(config, origin, id, target),
            "pause" | "resume" if target.is_none() => return Some("请指定开发任务号。".into()),
            _ => {}
        }
        let Some(index) = self.tasks.iter().rposition(|task| {
            if task.origin != origin {
                return false;
            }
            if let Some(target) = target {
                return task.id == target;
            }
            if task.closed {
                return false;
            }
            match action {
                "retry" => task.phase.retryable() && task.merge_id().is_none(),
                "cancel" => task.phase.active(),
                _ => true,
            }
        }) else {
            return Some("没有匹配的任务。".into());
        };
        if action == "cancel" && self.merging(Some(self.tasks[index].id)) {
            return Some("正在处理合并，请先取消合并任务。".into());
        }
        let task = &mut self.tasks[index];
        match action {
            _ if task.closed => Some(task.status()),
            "cancel" if task.merging_now() => Some("合并已开始，不可取消，请等待合并结果。".into()),
            _ if (action == "cancel" && task.phase.active())
                || (action == "pause" && task.can_pause()) =>
            {
                task.transition(if action == "pause" {
                    Phase::Paused
                } else {
                    Phase::Cancelled
                });
                if task.progress.is_some() {
                    self.outbox.push_back(task.reply(task.status()));
                }
                Some(task.status())
            }
            _ if (action == "retry" && task.phase.retryable() && task.merge_id().is_none())
                || (action == "resume" && task.phase == Phase::Paused) =>
            {
                if task.forgotten(&self.contexts) {
                    return Some("该上下文已移除，请重新发起任务。".into());
                }
                task.transition(Phase::Retried);
                let retry = Task {
                    retry: task.job == Job::Build && action == "retry",
                    id,
                    phase: Phase::Queued,
                    progress: None,
                    topic: Some(task.topic.unwrap_or(task.id)),
                    parent: if task.job == Job::Build {
                        task.parent
                    } else {
                        Some(task.id)
                    },
                    prompt: std::mem::take(&mut task.prompt),
                    attachment: task.attachment.take(),
                    ..task.clone()
                };
                self.enqueue(config, retry)
            }
            _ => Some(task.status()),
        }
    }
}
