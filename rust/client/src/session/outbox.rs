use super::*;
use std::collections::HashMap;

const MAX_IN_FLIGHT: usize = 16;

pub(super) fn enqueue(store: &mut Store, mut params: Value, draft: Option<&Draft>) -> Result<()> {
    let room = params["conversation"].as_i64();
    let valid_content = match params.get("text") {
        Some(text) => text
            .as_str()
            .is_some_and(|s| !s.is_empty() && !s.contains('\0')),
        None => params["forward"].as_i64().is_some_and(|id| id > 0) || params["bundle"].is_array(),
    };
    if room.is_none_or(|id| id <= 0)
        || !valid_content
        || params
            .get("reply_to")
            .is_some_and(|v| v.as_i64().is_none_or(|id| id <= 0))
        || draft.is_some_and(|d| room != Some(d.conversation) || params["text"] != d.text)
    {
        return Err(Error::Rejected("无效的消息格式".into()));
    }
    params["client_id"] = rand::random_range(1..=i64::MAX).into();
    wire::encode(u64::MAX, "send_message", &params)?;
    store.enqueue(&params, draft)?;
    Ok(())
}

#[derive(Default)]
pub(super) struct Sending {
    by_request: HashMap<u64, Value>,
}

impl Sending {
    pub(super) fn contains(&self, id: i64) -> bool {
        self.by_request.values().any(|p| p["client_id"] == id)
    }

    pub(super) async fn flush(&mut self, store: &Store, wire: &mut Wire) -> Result<()> {
        let free = MAX_IN_FLIGHT - self.by_request.len();
        if free == 0 {
            return Ok(());
        }
        let busy: Vec<_> = self
            .by_request
            .values()
            .filter_map(|params| params["conversation"].as_i64())
            .collect();
        for params in store.ready(&busy, free)? {
            let request = wire.start("send_message", &params).await?;
            self.by_request.insert(request, params);
        }
        Ok(())
    }
}

impl Session<'_> {
    pub(super) async fn finish_sends(&mut self, wire: &mut Wire) -> Result<bool> {
        let mut changed = false;
        while let Some(reply) = wire.next_reply() {
            let params = self
                .sending
                .by_request
                .remove(&reply.id)
                .ok_or(Error::Disconnected)?;
            let id = params["client_id"].as_i64().ok_or(Error::Disconnected)?;
            let room = params["conversation"].as_i64();
            match reply.result {
                Ok(result)
                    if result["id"].as_i64().is_some_and(|n| n > 0)
                        && result["client_id"] == id
                        && room.is_some()
                        && result["conversation"].as_i64() == room =>
                {
                    self.store.remove(id)?;
                    self.emit(Event::Reply {
                        method: "send_message",
                        params,
                        result,
                    })
                    .await?;
                }
                Ok(_) => return Err(Error::Disconnected),
                Err(Error::Rejected(reason)) => match (reply.code, room) {
                    (Some(code @ (-32015 | -32020 | -32021)), Some(room)) => {
                        self.store
                            .reject_room(room, &reason, RoomRejection::Restricted(code))?;
                    }
                    // 转发来源失效、投票和全员提醒权限不足也会返回 -32006。
                    (Some(-32006), Some(room))
                        if params["text"].is_string()
                            && params["poll_options"].is_null()
                            && params["mention_all"] != true =>
                    {
                        self.store
                            .reject_room(room, &reason, RoomRejection::Unavailable)?;
                    }
                    _ => self.store.failure(id, &reason, reply.code)?,
                },
                Err(e) => return Err(e),
            }
            changed = true;
        }
        Ok(changed)
    }
}
