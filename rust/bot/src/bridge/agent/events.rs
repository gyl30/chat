use super::{Adapter, Answer, valid_thread};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

pub(super) struct Events<'a> {
    adapter: &'a Adapter,
    expected: Option<&'a str>,
    id: Option<String>,
    text: String,
    text_block: Option<u64>,
    complete: bool,
}

impl<'a> Events<'a> {
    pub(super) fn new(adapter: &'a Adapter, expected: Option<&'a str>) -> Option<Self> {
        matches!(adapter, Adapter::Codex | Adapter::Claude).then_some(Self {
            adapter,
            expected,
            id: None,
            text: String::new(),
            text_block: None,
            complete: false,
        })
    }

    pub(super) fn preview(&self) -> &str {
        &self.text
    }

    pub(super) fn push(&mut self, line: &[u8]) -> Result<()> {
        let event: Value = serde_json::from_slice(line)?;
        let kind = event["type"].as_str().context("无效的 Agent 事件")?;
        let claude = matches!(self.adapter, Adapter::Claude);
        if claude && !event["parent_tool_use_id"].is_null() {
            return Ok(());
        }
        let id = if claude {
            &event["session_id"]
        } else {
            &event["thread_id"]
        };
        if let Some(id) = id.as_str() {
            ensure!(
                valid_thread(id)
                    && self.expected.is_none_or(|s| s == id)
                    && self.id.as_deref().is_none_or(|s| s == id),
                "Agent 返回了意外的会话"
            );
            if self.id.is_none() {
                self.id = Some(id.to_owned());
            }
        }
        ensure!(!self.complete, "Agent 结束后仍在输出");
        if claude {
            self.claude(kind, &event)?;
        } else {
            match kind {
                "item.completed"
                    if event["item"]["type"] == "agent_message"
                        && matches!(
                            event["item"]["phase"].as_str(),
                            None | Some("commentary" | "final_answer")
                        ) =>
                {
                    self.text = event["item"]["text"]
                        .as_str()
                        .context("Codex 缺少回复文字")?
                        .to_owned();
                }
                "turn.completed" => self.complete = true,
                "turn.failed" => bail!("Codex 执行失败"),
                _ => {}
            }
        }
        ensure!(
            self.text.is_empty() || self.id.is_some(),
            "Agent 未返回会话 ID"
        );
        Ok(())
    }

    fn claude(&mut self, kind: &str, event: &Value) -> Result<()> {
        match kind {
            "stream_event" => {
                let part = &event["event"];
                let index = part["index"].as_u64();
                match part["type"].as_str() {
                    Some("message_start") => {
                        self.text_block = None;
                        self.text.clear();
                    }
                    Some("content_block_start") if part["content_block"]["type"] == "text" => {
                        self.text_block = index
                    }
                    Some("content_block_delta")
                        if index.is_some()
                            && index == self.text_block
                            && part["delta"]["type"] == "text_delta" =>
                    {
                        self.text.push_str(
                            part["delta"]["text"]
                                .as_str()
                                .context("无效的 Claude 文字片段")?,
                        );
                    }
                    Some("content_block_stop") => self.text_block = None,
                    _ => {}
                }
            }
            "assistant" if event["message"]["role"] == "assistant" && event["error"].is_null() => {
                if let Some(parts) = event["message"]["content"].as_array() {
                    let text = parts
                        .iter()
                        .filter(|p| p["type"] == "text")
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>();
                    if !text.is_empty() {
                        self.text = text.join("\n");
                    }
                }
            }
            "result" => {
                ensure!(
                    event["subtype"] == "success" && event["is_error"] == false,
                    "Claude 执行失败"
                );
                self.text = event["result"]
                    .as_str()
                    .context("Claude 缺少最终回复")?
                    .to_owned();
                self.complete = true;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Answer> {
        ensure!(self.complete && self.id.is_some(), "Agent 未返回完整结果");
        Ok(Answer {
            text: self.text,
            thread_id: self.id,
            waiting: false,
        })
    }
}
