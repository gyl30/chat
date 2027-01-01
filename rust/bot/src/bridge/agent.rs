use super::queue::{Origin, Phase, Task};
use crate::api::{Bot, Edit};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Adapter {
    #[default]
    Text,
    Json,
    Codex,
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum Session {
    Local(Program),
    Callback(Webhook),
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Webhook {
    #[serde(default)]
    require_approval: bool,
    webhook: String,
    timeout_seconds: Option<u64>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Program {
    #[serde(default)]
    require_approval: bool,
    #[serde(default)]
    stream: bool,
    program: PathBuf,
    #[serde(default)]
    adapter: Adapter,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<PathBuf>,
    thread_id: Option<String>,
    timeout_seconds: Option<u64>,
}

#[derive(Deserialize)]
pub(super) struct Answer {
    pub text: String,
    #[serde(default)]
    pub waiting: bool,
    #[serde(skip)]
    pub thread_id: Option<String>,
}

impl Session {
    pub fn requires_approval(&self) -> bool {
        match self {
            Self::Local(program) => program.require_approval,
            Self::Callback(callback) => callback.require_approval,
        }
    }

    fn timeout_seconds(&self) -> u64 {
        match self {
            Self::Local(program) => program.timeout_seconds.unwrap_or(300),
            Self::Callback(callback) => callback.timeout_seconds.unwrap_or(30),
        }
    }

    pub fn failure(&self, error: &anyhow::Error) -> (Phase, String) {
        if error.is::<tokio::time::error::Elapsed>()
            || error
                .downcast_ref::<reqwest::Error>()
                .is_some_and(reqwest::Error::is_timeout)
        {
            return (
                Phase::TimedOut,
                format!(
                    "任务超时，已超过 {} 秒。重试前请先确认任务是否已生效。",
                    self.timeout_seconds()
                ),
            );
        }
        let message = match self {
            Self::Local(_) => "Agent 执行失败。请检查本机程序的配置、权限和输出格式。",
            Self::Callback(_) => "本机回调失败。请检查回调服务状态和响应格式。",
        };
        (Phase::Failed, message.into())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=86400).contains(&self.timeout_seconds()),
            "timeout_seconds 超出范围"
        );
        match self {
            Self::Local(program) => program.validate(),
            Self::Callback(callback) => callback.url().map(|_| ()),
        }
    }

    pub fn streams(&self) -> bool {
        matches!(self,Self::Local(program) if program.stream)
    }

    pub async fn invoke(
        &self,
        task: Task,
        thread: Option<String>,
        bot: Bot,
        private: i64,
    ) -> Result<Answer> {
        let limit = Duration::from_secs(self.timeout_seconds());
        let answer = match self {
            Self::Local(program) => {
                program
                    .invoke(&task, thread.as_ref(), &bot, private, limit)
                    .await?
            }
            Self::Callback(callback) => callback.invoke(&task, private, limit).await?,
        };
        ensure!(
            !answer.text.trim().is_empty() && !answer.text.contains('\0'),
            "Agent 未返回有效文字"
        );
        ensure!(
            serde_json::to_vec(&answer.text)?.len() <= 60 * 1024,
            "回复过长，请通过文件发送"
        );
        Ok(answer)
    }
}

impl Webhook {
    fn url(&self) -> Result<url::Url> {
        let url = url::Url::parse(&self.webhook)?;
        let local = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        ensure!(
            local
                && matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none(),
            "webhook 必须是本机回环 IP 地址"
        );
        Ok(url)
    }

    async fn invoke(&self, task: &Task, private: i64, limit: Duration) -> Result<Answer> {
        let sender = match task.origin {
            Origin::Private => None,
            Origin::Group { sender, .. } => Some(sender),
        };
        let mut response = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(limit)
            .build()?
            .post(self.url()?)
            .header("Idempotency-Key", format!("bridge-{}", task.id))
            .json(&serde_json::json!({
                "update_id": task.id,
                "parent_id": task.parent,
                "message_id": task.source_id,
                "session": task.session,
                "conversation": task.origin.conversation().unwrap_or(private),
                "sender": sender,
                "text": task.prompt,
                "attachment": task.attachment
            }))
            .send()
            .await
            .map_err(|e| e.without_url())?;
        ensure!(response.status().is_success(), "本机回调失败");
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.without_url())? {
            ensure!(bytes.len() + chunk.len() <= 64 * 1024, "回调响应过大");
            bytes.extend_from_slice(&chunk);
        }
        if bytes.is_empty() {
            return Ok(Answer {
                text: "已转交任务。".into(),
                waiting: false,
                thread_id: None,
            });
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

impl Program {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.program.is_absolute() && self.program.is_file(),
            "program 必须指向本机可执行文件的绝对路径"
        );
        ensure!(
            !self.stream || matches!(self.adapter, Adapter::Text),
            "stream 仅支持 text 适配器"
        );
        if let Some(dir) = &self.cwd {
            ensure!(dir.is_absolute() && dir.is_dir(), "cwd 必须是本地绝对目录");
        }
        if let Some(id) = &self.thread_id {
            ensure!(
                matches!(self.adapter, Adapter::Codex) && valid_thread(id),
                "仅 Codex 可指定有效的 thread_id"
            );
        }
        ensure!(
            !matches!(self.adapter, Adapter::Codex) || self.args.is_empty(),
            "Codex 适配器不接受额外参数"
        );
        Ok(())
    }

    async fn invoke(
        &self,
        task: &Task,
        thread: Option<&String>,
        bot: &Bot,
        private: i64,
        limit: Duration,
    ) -> Result<Answer> {
        let thread = thread.or(match task.origin {
            Origin::Private => self.thread_id.as_ref(),
            Origin::Group { .. } => None,
        });
        let prompt = &task.prompt;
        let mut cmd = Command::new(&self.program);
        cmd.env_clear();
        for key in [
            "HOME",
            "PATH",
            "LANG",
            "USER",
            "TMPDIR",
            "CODEX_HOME",
            "SYSTEMROOT",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("CHAT_SESSION", &task.session)
            .env("CHAT_UPDATE_ID", task.id.to_string())
            .env("CHAT_MESSAGE_ID", task.source_id.to_string())
            .env(
                "CHAT_CONVERSATION",
                task.origin.conversation().unwrap_or(private).to_string(),
            )
            .env("CHAT_CONTEXT", task.thread_key());
        if let Some(parent) = task.parent {
            cmd.env("CHAT_PARENT_ID", parent.to_string());
        }
        if let Origin::Group { sender, .. } = task.origin {
            cmd.env("CHAT_SENDER", sender.to_string());
        }
        if let Some(attachment) = &task.attachment {
            cmd.env("CHAT_ATTACHMENT", serde_json::to_string(attachment)?);
        }
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        match self.adapter {
            Adapter::Text | Adapter::Json => {
                cmd.args(&self.args);
            }
            Adapter::Codex => {
                cmd.args(["exec", "--sandbox", "read-only", "--json"]);
                if let Some(thread) = thread {
                    ensure!(valid_thread(thread), "Codex 会话 ID 无效");
                    cmd.args(["resume", thread]);
                }
                cmd.arg("-");
            }
        }
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("启动 Agent 失败")?;
        let mut stdin = child.stdin.take().context("无法写入 Agent")?;
        let mut stdout = child
            .stdout
            .take()
            .context("无法读取 Agent")?
            .take(4 * 1024 * 1024 + 1);
        let mut bytes = Vec::new();
        let execution = async {
            let send = async {
                stdin.write_all(prompt.as_bytes()).await?;
                drop(stdin);
                Ok::<_, std::io::Error>(())
            };
            let read = async {
                let Some(message_id) = task.progress else {
                    stdout.read_to_end(&mut bytes).await?;
                    return Ok(());
                };
                let mut sent = 0;
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                tick.tick().await;
                loop {
                    tokio::select! {
                        n = stdout.read_buf(&mut bytes) => {
                            if n? == 0 {
                                break;
                            }
                        }
                        _ = tick.tick() => {
                            if bytes.len() > sent && bytes.len() <= 60 * 1024
                                && let Ok(text) = std::str::from_utf8(&bytes)
                                && !text.trim().is_empty() && !text.contains('\0')
                                && serde_json::to_vec(text)?.len() <= 60 * 1024
                            {
                                let edit = Edit {
                                    conversation: task.origin.conversation(),
                                    message_id,
                                    text: text.to_owned(),
                                    markdown: true,
                                };
                                let _ = timeout(Duration::from_secs(3), bot.edit(edit)).await;
                                sent = bytes.len();
                            }
                        }
                    }
                }
                Ok::<_, std::io::Error>(())
            };
            tokio::try_join!(send, read)?;
            ensure!(bytes.len() <= 4 * 1024 * 1024, "Agent 输出过大");
            ensure!(child.wait().await?.success(), "Agent 返回失败");
            Ok::<_, anyhow::Error>(())
        };
        match timeout(limit, execution).await {
            Ok(result) => result?,
            Err(elapsed) => {
                let _ = child.kill().await;
                return Err(elapsed.into());
            }
        }
        let output = String::from_utf8(bytes)?;
        let answer = match self.adapter {
            Adapter::Json => serde_json::from_str(&output)?,
            Adapter::Text => Answer {
                waiting: false,
                text: output,
                thread_id: None,
            },
            Adapter::Codex => {
                let answer = codex_output(&output)?;
                ensure!(
                    thread.is_none() || thread == answer.thread_id.as_ref(),
                    "Codex 返回了意外的会话"
                );
                answer
            }
        };
        Ok(answer)
    }
}

fn valid_thread(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && !id.starts_with('-')
}

fn codex_output(output: &str) -> Result<Answer> {
    let mut id = None;
    let mut message = None;
    let mut complete = false;
    for line in output.lines() {
        let event: Value = serde_json::from_str(line)?;
        match event["type"].as_str() {
            Some("thread.started") => {
                id = event["thread_id"]
                    .as_str()
                    .filter(|s| valid_thread(s))
                    .map(String::from)
            }
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                message = event["item"]["text"].as_str().map(String::from);
            }
            Some("turn.completed") => complete = true,
            Some("turn.failed") => anyhow::bail!("Codex 执行失败"),
            _ => {}
        }
    }
    ensure!(complete && id.is_some(), "Codex 未返回完整结果");
    Ok(Answer {
        text: message.context("Codex 缺少最终回复")?,
        thread_id: id,
        waiting: false,
    })
}
