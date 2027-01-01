mod agent;

use crate::api::{Bot, Message, Receive};
use agent::Session;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    state: PathBuf,
    default: String,
    sessions: BTreeMap<String, Session>,
    offset: Option<u64>,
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
    pending: Option<Delivery>,
}

// offset points to the update being handled until its reply is acknowledged.
#[derive(Deserialize, Serialize)]
#[serde(tag = "phase")]
enum Delivery {
    Started,
    Ready { text: String },
}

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

    async fn deliver(&mut self, bot: &Bot, path: &Path) -> Result<()> {
        let text = match &self.pending {
            None => return Ok(()),
            Some(Delivery::Ready { text }) => text.clone(),
            Some(Delivery::Started) => {
                "上次执行中断，结果未知。请检查任务状态后再决定是否重发。".to_owned()
            }
        };
        let reply = Message {
            conversation: None,
            text,
            markdown: true,
            reply_to: Some(self.offset as i64),
            key: Some(format!("bridge-{}", self.offset)),
        };
        if let Err(error) = bot.send(reply).await {
            // A withdrawn request is no longer a valid reply target. Never
            // publish its answer out of context or stall subsequent requests.
            let invalid = error
                .downcast_ref::<reqwest::Error>()
                .and_then(reqwest::Error::status)
                == Some(reqwest::StatusCode::BAD_REQUEST);
            if !invalid
                || updates(bot, self.offset, 0)
                    .await?
                    .updates
                    .first()
                    .is_some_and(|update| update.update_id == self.offset)
            {
                return Err(error);
            }
        }
        self.offset += 1;
        self.pending = None;
        self.save(path)
    }

    async fn poll(&mut self, bot: &Bot, config: &Config, once: bool) -> Result<()> {
        self.deliver(bot, &config.state).await?;
        let page = updates(bot, self.offset, if once { 0 } else { 25 }).await?;
        for update in page.updates {
            self.offset = update.update_id;
            self.pending = Some(Delivery::Started);
            self.save(&config.state)?;
            let text = match config.dispatch(&update, &mut self.threads).await {
                Ok(answer) => answer,
                Err(e) => {
                    eprintln!("处理消息 {} 时出错，{e}", self.offset);
                    "Agent 执行失败或超时。请在本机检查任务状态。".to_owned()
                }
            };
            self.pending = Some(Delivery::Ready { text });
            self.save(&config.state)?;
            self.deliver(bot, &config.state).await?;
        }
        Ok(())
    }
}

impl Config {
    async fn dispatch(
        &self,
        update: &Update,
        threads: &mut BTreeMap<String, String>,
    ) -> Result<String> {
        let text = &update.message.text;
        if text.trim() == "/sessions" {
            let names = self.sessions.keys().cloned().collect::<Vec<_>>().join("、");
            return Ok(format!("可用会话：{names}\n默认会话：{}", self.default));
        }
        let (name, prompt) = match text.strip_prefix('@') {
            Some(target) => target
                .split_once(char::is_whitespace)
                .unwrap_or((target, "")),
            None => (self.default.as_str(), text.as_str()),
        };
        let Some(session) = self.sessions.get(name) else {
            return Ok("找不到该会话。发送 /sessions 查看可用会话。".to_owned());
        };
        ensure!(!prompt.trim().is_empty(), "缺少输入");
        let answer = session
            .invoke(name, update.update_id, prompt, threads.get(name))
            .await?;
        if let Some(id) = answer.thread_id {
            threads.insert(name.to_owned(), id);
        }
        Ok(answer.text)
    }
}

async fn updates(bot: &Bot, offset: u64, timeout: u8) -> Result<Page> {
    let page: Page = serde_json::from_value(
        bot.receive(Receive {
            offset,
            timeout,
            scope: None,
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
            let state: State = serde_json::from_reader(file)?;
            ensure!(
                state.bot == identity && state.endpoint == bot.endpoint,
                "状态文件属于其他机器人"
            );
            return Ok(state);
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let mut offset = config.offset.unwrap_or(0);
    if config.offset.is_none() {
        loop {
            let page = updates(bot, offset, 0).await?;
            let Some(last) = page.updates.last() else {
                break;
            };
            offset = last.update_id + 1;
        }
    }
    let state = State {
        bot: identity,
        endpoint: bot.endpoint.clone(),
        offset,
        threads: BTreeMap::new(),
        pending: None,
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

pub async fn run(bot: &Bot, config_path: &Path, once: bool) -> Result<()> {
    let config: Config = serde_json::from_reader(File::open(config_path)?)?;
    ensure!(config.state.is_absolute(), "state 必须是绝对路径");
    ensure!(
        config.sessions.contains_key(&config.default),
        "缺少默认会话"
    );
    for (name, session) in &config.sessions {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)),
            "会话名无效"
        );
        session.validate()?;
    }
    fs::create_dir_all(config.state.parent().context("缺少状态目录")?)?;
    let mut lock_path = config.state.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock = File::options().create(true).append(true).open(lock_path)?;
    lock.try_lock().context("该状态文件已被占用")?;

    let mut delay = 1;
    let mut state = None;
    loop {
        let attempt = async {
            let state = match &mut state {
                Some(s) => s,
                None => state.insert(open_state(bot, &config).await?),
            };
            state.poll(bot, &config, once).await
        }
        .await;
        match attempt {
            Err(e) if !once && retryable(&e) => {
                eprintln!("Bot API 暂时不可用，{delay} 秒后重试");
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(30);
            }
            Ok(()) if !once => delay = 1,
            result => return result,
        }
    }
}
