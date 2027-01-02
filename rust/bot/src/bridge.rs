mod agent;
mod queue;

use crate::api::{Bot, Edit, Message, Receive, Scope};
use agent::{Answer, Session};
use anyhow::{Context, Result, ensure};
use queue::{Attachment, Group, Job, Origin, Phase, Queue, Reply, ReplyKind};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use tokio::task::JoinSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    state: PathBuf,
    default: String,
    sessions: BTreeMap<String, Session>,
    #[serde(default)]
    roles: BTreeMap<String, String>,
    #[serde(default)]
    report_state: bool,
    offset: Option<u64>,
    #[serde(default)]
    groups: BTreeMap<i64, Group>,
    #[serde(default)]
    attachments: bool,
}

impl Config {
    fn extended(&self) -> bool {
        self.attachments
            || !self.groups.is_empty()
            || self
                .sessions
                .values()
                .any(|s| matches!(s, Session::Callback(_)))
    }
}

#[derive(Deserialize)]
struct Page {
    updates: Vec<Update>,
}

#[derive(Deserialize)]
struct Update {
    update_id: u64,
    message: Incoming,
}

#[derive(Deserialize)]
struct Incoming {
    id: u64,
    text: String,
    conversation: Option<i64>,
    sender: Option<i64>,
    attachment: Option<Attachment>,
    alias: Option<String>,
    #[serde(default)]
    mentions: Vec<String>,
    context: Option<queue::routing::Context>,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Identity {
    id: u64,
    conversation: u64,
}

#[derive(Deserialize, Serialize)]
struct State {
    endpoint: String,
    bot: Identity,
    offset: u64,
    threads: BTreeMap<String, String>,
    #[serde(default)]
    queue: Queue,
    #[serde(skip_serializing)]
    pending: Option<Delivery>,
}

#[derive(Deserialize)]
#[serde(tag = "phase")]
enum Delivery {
    Started,
    Ready { text: String },
}

const INTERRUPTED: &str = "上次执行中断，结果未知。请检查任务状态后再决定是否重发。";

impl Reply {
    async fn publish(&self, bot: &Bot, config: &Config, starting: bool) -> Result<Option<i64>> {
        let owner_notice = self.kind == ReplyKind::OwnerApproval;
        let conversation = if owner_notice {
            None
        } else {
            self.origin.conversation()
        };
        let delivery = if let Some(message_id) = self.edit {
            bot.edit(Edit {
                message_id,
                text: self.text.clone(),
                markdown: true,
                conversation,
            })
            .await
        } else {
            let prefix = match self.kind {
                ReplyKind::OwnerApproval => "bridge-approval",
                ReplyKind::Pending => "bridge-pending",
                ReplyKind::Control => "bridge-control",
                ReplyKind::Answer if starting => "bridge-start",
                ReplyKind::Answer => "bridge",
            };
            bot.send(Message {
                text: self.text.clone(),
                markdown: true,
                conversation,
                reply_to: (!owner_notice).then_some(self.batch.unwrap_or(self.id)),
                key: Some(format!("{prefix}-{}", self.id)),
            })
            .await
        };
        match delivery {
            Ok(value) => Ok(Some(
                value["message_id"].as_i64().context("消息 ID 超出范围")?,
            )),
            Err(error) => {
                let invalid = error
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status)
                    == Some(reqwest::StatusCode::BAD_REQUEST);
                if invalid
                    && updates(bot, config, self.id as u64, 0)
                        .await?
                        .updates
                        .first()
                        .is_none_or(|u| u.message.id != self.id as u64)
                {
                    return Ok(None);
                }
                Err(error)
            }
        }
    }
}

type Worker = JoinSet<Result<Answer>>;

impl State {
    fn save(&self, path: &Path) -> Result<()> {
        let dir = path.parent().context("状态目录无效")?;
        let tmp = NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(())
    }

    fn recover(&mut self, config: &Config) -> Result<()> {
        if let Some(pending) = self.pending.take() {
            let text = match pending {
                Delivery::Started => INTERRUPTED.into(),
                Delivery::Ready { text } => text,
            };
            self.queue.outbox.push_back(Reply {
                batch: None,
                id: self.offset as i64,
                text,
                origin: Origin::Private,
                edit: None,
                kind: ReplyKind::Answer,
                session: None,
            });
            self.offset += 1;
        }
        self.queue.tasks.retain(|task| {
            config.allowed(task.origin, Some(&task.session))
                && config.sessions[&task.session].runner() == (task.job != Job::Chat)
        });
        let waiting = self
            .queue
            .tasks
            .iter()
            .filter(|t| t.job == Job::Build && t.phase == Phase::WaitingReply)
            .map(|t| t.id)
            .collect::<Vec<_>>();
        self.queue.tasks.retain(|task| {
            task.merge_id().is_none_or(|id| {
                !matches!(
                    task.phase,
                    Phase::PendingApproval | Phase::Queued | Phase::Approved
                ) || waiting.contains(&id)
            })
        });
        self.queue
            .outbox
            .retain(|reply| config.allowed(reply.origin, reply.session.as_deref()));
        for task in &mut self.queue.tasks {
            if task.phase == Phase::Queued && config.sessions[&task.session].requires_approval() {
                task.request_approval(&mut self.queue.outbox);
            } else if task.phase == Phase::Running {
                task.transition(Phase::Failed);
                self.queue
                    .outbox
                    .push_back(task.reply(format!("{INTERRUPTED}\n\n{}", task.status())));
            }
        }
        self.save(&config.state)
    }

    async fn start(&mut self, bot: &Bot, config: &Config, worker: &mut Worker) -> Result<()> {
        for task in &mut self.queue.tasks {
            if !matches!(task.phase, Phase::Queued | Phase::Approved) {
                continue;
            }
            if task.collect.is_some() {
                let page = updates(bot, config, task.source_id as u64, 0).await?;
                match task.collect_answers(page.updates.into_iter().next().map(|u| u.message)) {
                    Ok(false) => continue,
                    Err(e) => {
                        task.transition(Phase::Failed);
                        self.queue.outbox.push_back(task.reply(e.to_string()));
                        self.save(&config.state)?;
                        return Ok(());
                    }
                    Ok(true) => {}
                }
            }
            let session = config.sessions[&task.session].clone();
            if session.streams() {
                let mut progress = task.clone();
                progress.phase = Phase::Running;
                task.progress = progress
                    .reply(progress.status())
                    .publish(bot, config, true)
                    .await?;
                if task.progress.is_none() {
                    task.transition(Phase::Cancelled);
                    task.prompt.clear();
                    self.save(&config.state)?;
                    return Ok(());
                }
            }
            task.transition(Phase::Running);
            let thread = self.threads.get(&task.thread_key()).cloned();
            let job = task.clone();
            self.save(&config.state)?;
            let private = self.bot.conversation as i64;
            let bot = bot.clone();
            worker.spawn(async move { session.invoke(job, thread, bot, private).await });
            break;
        }
        Ok(())
    }

    fn finish(&mut self, config: &Config, answer: Result<Answer>) -> Result<()> {
        let task = self
            .queue
            .tasks
            .iter_mut()
            .find(|t| t.phase == Phase::Running)
            .context("没有运行中的任务")?;
        let mut merged = None;
        let text = match answer {
            Ok(answer) => {
                if let Some(id) = answer.thread_id {
                    self.threads.insert(task.thread_key(), id);
                }
                if answer.waiting {
                    task.transition(Phase::WaitingReply);
                    format!("{}\n\n{}", answer.text, task.status())
                } else {
                    task.attachment = None;
                    task.prompt.clear();
                    task.transition(Phase::Completed);
                    merged = task.merge_id();
                    answer.text
                }
            }
            Err(e) => {
                let (phase, message) = config.sessions[&task.session].failure(&e);
                task.transition(phase);
                format!("{message}\n\n{}", task.status())
            }
        };
        self.queue.outbox.push_back(task.reply(text));
        if let Some(target) = merged
            && let Some(source) = self.queue.tasks.iter_mut().find(|t| t.id == target)
        {
            source.transition(Phase::Completed);
            source.prompt.clear();
            source.attachment = None;
        }
        self.queue.trim();
        self.save(&config.state)
    }

    async fn poll(
        &mut self,
        bot: &Bot,
        config: &Config,
        worker: &mut Worker,
        once: bool,
        polled: &mut bool,
    ) -> Result<bool> {
        while let Some(reply) = self.queue.outbox.front() {
            let needs_approval =
                matches!(reply.kind, ReplyKind::Pending | ReplyKind::OwnerApproval);
            if !needs_approval
                || self
                    .queue
                    .tasks
                    .iter()
                    .any(|t| t.id == reply.id && t.phase == Phase::PendingApproval)
            {
                reply.publish(bot, config, false).await?;
            }
            self.queue.outbox.pop_front();
            self.save(&config.state)?;
        }
        if worker.is_empty() {
            self.start(bot, config, worker).await?;
            if !self.queue.outbox.is_empty() {
                return Ok(false);
            }
        }
        if config.report_state {
            bot.report_state(&self.queue.snapshot()).await?;
        }
        if once && *polled && worker.is_empty() {
            return Ok(true);
        }
        let waiting = self
            .queue
            .tasks
            .iter()
            .any(|t| t.collect.is_some() && matches!(t.phase, Phase::Queued | Phase::Approved));
        let timeout = if once {
            0
        } else if waiting {
            3
        } else {
            25
        };
        tokio::select! {
            biased;
            Some(answer) = worker.join_next(), if !worker.is_empty() => self.finish(config, answer?)?,
            incoming = updates(bot, config, self.offset, timeout), if !once || !*polled => {
                let page = incoming?;
                *polled = true;
                if page.updates.is_empty() {
                    return Ok(false);
                }
                for update in page.updates {
                    self.accept(config, update);
                }
                if !worker.is_empty() && !self.queue.tasks.iter().any(|t| t.phase == Phase::Running) {
                    worker.shutdown().await;
                }
                self.save(&config.state)?;
            }
        }
        Ok(false)
    }
}

async fn updates(bot: &Bot, config: &Config, offset: u64, timeout: u8) -> Result<Page> {
    let scope = config.extended().then_some(Scope::All);
    let page: Page = serde_json::from_value(
        bot.receive(Receive {
            offset,
            timeout,
            scope,
        })
        .await?,
    )?;
    let mut next = offset.max(1);
    for update in &page.updates {
        ensure!(
            update.update_id == update.message.id
                && update.update_id >= next
                && update.update_id < i64::MAX as u64,
            "无效的 update_id"
        );
        next = update.update_id + 1;
    }
    Ok(page)
}

async fn open_state(bot: &Bot, config: &Config) -> Result<State> {
    let identity = serde_json::from_value(bot.me().await?["bot"].take())?;
    match File::open(&config.state) {
        Ok(file) => {
            let mut state: State = serde_json::from_reader(file)?;
            ensure!(
                state.bot == identity && state.endpoint == bot.endpoint(),
                "状态文件属于其他机器人"
            );
            state.recover(config)?;
            return Ok(state);
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut offset = config.offset.unwrap_or(0);
    if config.offset.is_none() {
        loop {
            let page = updates(bot, config, offset, 0).await?;
            let Some(last) = page.updates.last() else {
                break;
            };
            offset = last.update_id + 1;
        }
    }
    let state = State {
        bot: identity,
        endpoint: bot.endpoint().to_owned(),
        offset,
        threads: BTreeMap::new(),
        pending: None,
        queue: Queue::default(),
    };
    state.save(&config.state)?;
    Ok(state)
}

fn retryable(err: &anyhow::Error) -> bool {
    err.downcast_ref::<reqwest::Error>().is_some_and(|e| {
        e.is_connect()
            || e.is_timeout()
            || e.is_body()
            || e.is_request()
            || e.status()
                .is_some_and(|s| s.is_server_error() || s.as_u16() == 429)
    })
}

pub async fn watch(bot: &Bot, notify: bool) -> Result<serde_json::Value> {
    let profile = bot.me().await?;
    let seen = profile["last_seen"].as_i64().context("服务端未提供心跳")?;
    let online = profile["online"]
        .as_bool()
        .context("服务端未提供在线状态")?;
    let mut status = serde_json::json!({"last_seen":seen,"online":online});
    if notify && !online && seen > 0 {
        let sent=bot.send(Message {
            text:"Agent 桥接已超过 90 秒没有上报状态。请检查运行设备、网络和桥接服务。恢复后会继续读取积压消息。".into(),
            markdown:false,conversation:None,reply_to:None,key:Some(format!("bridge-offline-{seen}"))
        }).await?;
        status["message_id"] = sent["message_id"].clone();
    }
    Ok(status)
}

pub async fn run(bot: &Bot, config_path: &Path, once: bool) -> Result<()> {
    let config: Config = serde_json::from_reader(File::open(config_path)?)?;
    ensure!(config.state.is_absolute(), "state 必须是绝对路径");
    ensure!(
        config.sessions.contains_key(&config.default),
        "缺少默认会话"
    );
    let valid = |name: &str| {
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    };
    for (role, session) in &config.roles {
        ensure!(
            valid(role)
                && !config.sessions.contains_key(role)
                && config.sessions.contains_key(session),
            "角色无效，名称不能与会话重复"
        );
    }
    for (name, session) in &config.sessions {
        ensure!(valid(name), "会话名无效");
        session.validate()?;
    }
    for (id, group) in &config.groups {
        ensure!(
            *id > 0
                && !group.users.is_empty()
                && group.users.iter().all(|uid| *uid > 0)
                && !group.sessions.is_empty()
                && group
                    .sessions
                    .iter()
                    .all(|name| config.sessions.contains_key(name)),
            "群组必须明确指定获准的用户和会话"
        );
    }
    fs::create_dir_all(config.state.parent().context("缺少状态目录")?)?;
    let mut lock_path = config.state.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock = File::options().create(true).append(true).open(lock_path)?;
    lock.try_lock().context("该状态文件已被占用")?;

    let mut delay = 1;
    let mut worker = Worker::new();
    let mut polled = false;
    let mut state = None;
    loop {
        let attempt = async {
            let state = match &mut state {
                Some(s) => s,
                None => state.insert(open_state(bot, &config).await?),
            };
            state
                .poll(bot, &config, &mut worker, once, &mut polled)
                .await
        }
        .await;
        match attempt {
            Err(e) if !once && retryable(&e) => {
                eprintln!("Bot API 暂时不可用，{delay} 秒后重试");
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(30);
            }
            Ok(false) => delay = 1,
            result => return result.map(|_| ()),
        }
    }
}
