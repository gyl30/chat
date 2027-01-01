use crate::api::{Bot, Edit, Message};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{self, Read};

#[derive(Deserialize)]
#[serde(untagged)]
enum Hook {
    Stage {
        event_id: String,
        stage: String,
        summary: String,
        message_id: Option<i64>,
    },
    Stop {
        hook_event_name: String,
        session_id: String,
        turn_id: Option<String>,
        last_assistant_message: Option<String>,
    },
}

pub async fn report(bot: &Bot, conversation: Option<i64>) -> Result<Value> {
    let mut data = Vec::new();
    io::stdin().take(1024 * 1024 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= 1024 * 1024, "Hook 输入过长");
    let input: Hook = serde_json::from_slice(&data).context("无法读取 Hook 事件")?;
    let stop = matches!(input, Hook::Stop { .. });
    let (text, key) = match input {
        Hook::Stage {
            event_id,
            stage,
            summary,
            message_id,
        } => {
            ensure!(
                !summary.trim().is_empty() && !stage.trim().is_empty(),
                "阶段和总结不能为空"
            );
            let text = format!("**{stage}**\n\n{summary}");
            if let Some(message_id) = message_id {
                return bot
                    .edit(Edit {
                        conversation,
                        message_id,
                        text,
                        markdown: true,
                    })
                    .await;
            }
            (text, event_id)
        }
        Hook::Stop {
            hook_event_name,
            session_id,
            turn_id,
            last_assistant_message,
        } => {
            ensure!(hook_event_name == "Stop", "只接收 Stop 事件");
            let Some(last_assistant_message) =
                last_assistant_message.filter(|s| !s.trim().is_empty())
            else {
                return Ok(serde_json::json!({"continue":true}));
            };
            let id = serde_json::to_vec(&(session_id, turn_id, &last_assistant_message))?;
            (
                last_assistant_message,
                format!("stop-{:x}", Sha256::digest(id)),
            )
        }
    };
    let receipt = bot
        .send(Message {
            conversation,
            text,
            key: Some(key),
            markdown: true,
            reply_to: None,
        })
        .await?;
    if stop {
        Ok(serde_json::json!({"continue":true}))
    } else {
        Ok(receipt)
    }
}
