use super::{Config, Origin, Phase, Queue, Task};

const HELP: &str = "发送任务到默认会话，或用 `@会话名 任务内容` 指定会话。\n\n/sessions 查看会话\n/health 查看运行状态\n/status [ID] 查看任务\n/cancel [ID] 取消任务\n/retry [ID] 重试任务\n/help 查看帮助";

pub(super) fn command(text: &str) -> Option<(&str, Option<i64>)> {
    let text = text.trim().strip_prefix('/')?;
    let (name, number) = text
        .split_once(|ch: char| ch == '/' || ch.is_whitespace())
        .map_or((text, None), |(name, n)| (name, Some(n.trim())));
    matches!(
        name,
        "status" | "cancel" | "retry" | "help" | "sessions" | "health" | "approve" | "reject"
    )
    .then(|| (name, number.map(|s| s.parse().unwrap_or(0))))
}

impl Queue {
    fn health(&self, origin: Origin) -> String {
        let mut pending = Vec::new();
        let mut queued = 0;
        let mut running = 0;
        let mut failed = 0;
        for task in &self.tasks {
            if origin != Origin::Private && task.origin != origin {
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

    pub(super) fn control(
        &mut self,
        config: &Config,
        origin: Origin,
        id: i64,
        action: &str,
        target: Option<i64>,
    ) -> Option<String> {
        match action {
            "sessions" => return Some(config.sessions_for(origin)),
            "health" => return Some(self.health(origin)),
            "help" => {
                let mut text = HELP.to_owned();
                if origin == Origin::Private {
                    text += "\n/approve ID 批准任务\n/reject ID 拒绝任务";
                }
                return Some(text);
            }
            "approve" | "reject" => return Some(self.decide(origin, action, target)),
            "retry" if self.full() => return Some("任务队列已满，请稍后再试。".into()),
            _ => {}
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
            return Some("没有匹配的任务。".into());
        };
        match action {
            "cancel" if task.phase.active() => {
                task.transition(Phase::Cancelled);
                if task.progress.is_some() {
                    self.outbox.push_back(task.reply(task.status()));
                }
                Some(task.status())
            }
            "retry" if task.phase.retryable() => {
                task.transition(Phase::Retried);
                let retry = Task {
                    id,
                    phase: Phase::Queued,
                    progress: None,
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
