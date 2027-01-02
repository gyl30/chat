mod events;
mod runner;

use super::queue::{Origin, Phase, Task};
use crate::api::{Bot, Edit};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Adapter {
    #[default]
    Text,
    Json,
    Runner,
    Codex,
    Claude,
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

fn check_text(text: &str) -> Result<()> {
    ensure!(
        !text.trim().is_empty() && !text.contains('\0'),
        "Agent 未返回有效文字"
    );
    ensure!(
        serde_json::to_vec(text)?.len() <= 60 * 1024,
        "回复过长，请通过文件发送"
    );
    Ok(())
}

impl Session {
    pub fn runner(&self) -> bool {
        matches!(self, Self::Local(program) if matches!(program.adapter, Adapter::Runner))
    }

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
        if let Some(failure) = error.downcast_ref::<runner::Failure>() {
            return (Phase::Failed, failure.to_string());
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

    pub fn native_model(&self) -> bool {
        matches!(self, Self::Local(program) if matches!(program.adapter, Adapter::Claude | Adapter::Codex))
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
                timeout(
                    limit,
                    program.invoke(&task, thread.as_deref(), &bot, private),
                )
                .await??
            }
            Self::Callback(callback) => callback.invoke(&task, private, limit).await?,
        };
        check_text(&answer.text)?;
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
                "context": task.thread_key(),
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
            !self.stream || !matches!(self.adapter, Adapter::Json),
            "json 适配器不支持流式输出"
        );
        ensure!(
            cfg!(unix) || !matches!(self.adapter, Adapter::Runner),
            "Runner 需要 Unix 进程组"
        );
        if let Some(dir) = &self.cwd {
            ensure!(dir.is_absolute() && dir.is_dir(), "cwd 必须是本地绝对目录");
        }
        if let Some(id) = &self.thread_id {
            ensure!(
                matches!(self.adapter, Adapter::Codex | Adapter::Claude) && valid_thread(id),
                "仅 Codex 或 Claude 可指定有效的 thread_id"
            );
        }
        if matches!(self.adapter, Adapter::Codex | Adapter::Claude) && !self.args.is_empty() {
            ensure!(
                matches!(self.args.as_slice(), [flag, name]
                    if matches!(flag.as_str(), "-m" | "--model")
                        && !name.is_empty() && !name.starts_with('-')
                        && !name.contains(char::is_whitespace) && !name.contains('\0')),
                "原生适配器仅接受 -m 或 --model 和模型名称"
            );
        }
        Ok(())
    }

    fn command(&self, task: &Task, thread: Option<&str>, private: i64) -> Result<Command> {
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
        if let Some(id) = thread {
            ensure!(valid_thread(id), "Agent 会话 ID 无效");
        }
        match self.adapter {
            Adapter::Text | Adapter::Json | Adapter::Runner => {
                cmd.args(&self.args);
            }
            Adapter::Codex => {
                cmd.args(["exec", "--sandbox", "read-only", "--json"])
                    .args(&self.args);
                if let Some(thread) = thread {
                    cmd.args(["resume", thread]);
                }
                cmd.arg("-");
            }
            Adapter::Claude => {
                cmd.args([
                    "--print",
                    "--verbose",
                    "--output-format",
                    "stream-json",
                    "--tools",
                    "",
                    "--strict-mcp-config",
                    "--permission-mode",
                    "dontAsk",
                    "--disable-slash-commands",
                ]);
                if self.stream {
                    cmd.arg("--include-partial-messages");
                }
                if let [_, model] = self.args.as_slice() {
                    cmd.args(["--model", model]);
                }
                if let Some(thread) = thread {
                    cmd.args(["--resume", thread]);
                }
            }
        }
        Ok(cmd)
    }

    async fn invoke(
        &self,
        task: &Task,
        thread: Option<&str>,
        bot: &Bot,
        private: i64,
    ) -> Result<Answer> {
        let thread = thread.or(match task.origin {
            Origin::Private if task.context.is_empty() => self.thread_id.as_deref(),
            _ => None,
        });
        let prompt = &task.prompt;
        let mut cmd = self.command(task, thread, private)?;
        let mut runner = if matches!(self.adapter, Adapter::Runner) {
            let runner = runner::Runner::new()?;
            cmd.env("CHAT_OUTPUT_DIR", runner.dir.path())
                .env("CHAT_SCRATCH_DIR", runner.scratch.path());
            if task.retry {
                cmd.env("CHAT_RETRY", "1");
            }
            if let Some(target) = task.merge_id() {
                cmd.env("CHAT_MERGE_ID", target.to_string());
            }
            #[cfg(unix)]
            cmd.process_group(0);
            Some(runner)
        } else {
            None
        };
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("启动 Agent 失败")?;
        #[cfg(unix)]
        let group = runner
            .as_ref()
            .map(|_| runner::Group::new(&child))
            .transpose()?;
        let mut stdin = child.stdin.take().context("无法写入 Agent")?;
        let mut stdout = BufReader::new(
            child
                .stdout
                .take()
                .context("无法读取 Agent")?
                .take(4 * 1024 * 1024 + 1),
        );
        let mut events = events::Events::new(&self.adapter, thread);
        let mut bytes = Vec::new();
        let execution = async {
            let send = async {
                stdin.write_all(prompt.as_bytes()).await?;
                drop(stdin);
                Ok::<_, anyhow::Error>(())
            };
            let read = async {
                let mut sent = String::new();
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                tick.tick().await;
                loop {
                    tokio::select! {
                        result = async {
                            if events.is_some() || runner.is_some() {
                                stdout.read_until(b'\n', &mut bytes).await
                            } else {
                                stdout.read_buf(&mut bytes).await
                            }
                        } => {
                            let n = result?;
                            ensure!(stdout.get_ref().limit() > 0, "Agent 输出过大");
                            if !bytes.is_empty() {
                                if let Some(events) = &mut events {
                                    events.push(&bytes)?;
                                    bytes.clear();
                                } else if let Some(runner) = &mut runner {
                                    runner.push(&bytes)?;
                                    bytes.clear();
                                }
                            }
                            if n == 0 { break; }
                        }
                        _ = tick.tick(), if self.stream && task.progress.is_some() => {
                            let text = match &events {
                                Some(events) => events.preview(),
                                None => match &runner {
                                    Some(runner) => runner.progress.as_str(),
                                    None => std::str::from_utf8(&bytes).unwrap_or_default(),
                                },
                            };
                            if let Some(message_id) = task.progress
                                && text.len() <= 60 * 1024 && text != sent
                                && !text.trim().is_empty() && !text.contains('\0')
                            {
                                let preview = if runner.is_some() {
                                    format!("{text}\n\n{}", task.status())
                                } else {
                                    format!("任务 #{} · {} · 执行中\n\n{text}", task.id, task.session)
                                };
                                if serde_json::to_vec(&preview)?.len() > 60 * 1024 {
                                    continue;
                                }
                                let edit = Edit {
                                    conversation: task.origin.conversation(),
                                    message_id,
                                    text: preview,
                                    markdown: true,
                                };
                                if let Ok(Ok(_)) = timeout(Duration::from_secs(3), bot.edit(edit)).await {
                                    sent.clear();
                                    sent.push_str(text);
                                }
                            }
                        }
                    }
                }
                Ok::<_, anyhow::Error>(())
            };
            tokio::try_join!(send, read)?;
            Ok::<_, anyhow::Error>(child.wait().await?.success())
        };
        let success = execution.await?;
        #[cfg(unix)]
        drop(group);
        if let Some(runner) = runner {
            return runner.finish(success, bot, task).await;
        }
        ensure!(success, "Agent 返回失败");
        match events {
            Some(events) => events.finish(),
            None if matches!(self.adapter, Adapter::Json) => Ok(serde_json::from_slice(&bytes)?),
            None => Ok(Answer {
                waiting: false,
                text: String::from_utf8(bytes)?,
                thread_id: None,
            }),
        }
    }
}

fn valid_thread(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        && !id.starts_with('-')
}
