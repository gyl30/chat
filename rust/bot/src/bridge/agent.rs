use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Adapter {
    #[default]
    Text,
    Codex,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Session {
    program: PathBuf,
    #[serde(default)]
    adapter: Adapter,
    #[serde(default)]
    args: Vec<String>,
    cwd: Option<PathBuf>,
    thread_id: Option<String>,
    timeout_seconds: Option<u64>,
}

pub(super) struct Answer {
    pub text: String,
    pub thread_id: Option<String>,
}

impl Session {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.program.is_absolute() && self.program.is_file(),
            "program 必须指向本机可执行文件的绝对路径"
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
        if let Some(seconds) = self.timeout_seconds {
            ensure!((1..=86400).contains(&seconds), "timeout_seconds 超出范围");
        }
        ensure!(
            matches!(self.adapter, Adapter::Text) || self.args.is_empty(),
            "Codex 适配器不接受额外参数"
        );
        Ok(())
    }

    pub async fn invoke(
        &self,
        name: &str,
        id: u64,
        prompt: &str,
        thread: Option<&String>,
    ) -> Result<Answer> {
        let thread = thread.or(self.thread_id.as_ref());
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
        cmd.env("CHAT_SESSION", name)
            .env("CHAT_UPDATE_ID", id.to_string());
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        match self.adapter {
            Adapter::Text => {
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
            tokio::try_join!(send, stdout.read_to_end(&mut bytes))?;
            ensure!(bytes.len() <= 4 * 1024 * 1024, "Agent 输出过大");
            ensure!(child.wait().await?.success(), "Agent 返回失败");
            Ok::<_, anyhow::Error>(())
        };
        timeout(
            Duration::from_secs(self.timeout_seconds.unwrap_or(300)),
            execution,
        )
        .await??;
        let output = String::from_utf8(bytes)?;
        let answer = match self.adapter {
            Adapter::Text => Answer {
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
    })
}
