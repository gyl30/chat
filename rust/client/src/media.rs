use crate::Transfer;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};

const CHUNK: usize = 32 * 1024;
const MAX_SIZE: usize = 1024 * 1024;
const INVALID: &str = "头像数据无效";

#[derive(Copy, Clone, Debug, Hash, PartialEq, Eq)]
pub enum Avatar {
    User(i64),
    Group(i64),
}

impl Avatar {
    fn target(self) -> Value {
        match self {
            Self::User(_) => json!({}),
            Self::Group(group) => json!({"conversation":group}),
        }
    }
}

#[derive(Deserialize)]
struct Part {
    avatar_revision: i64,
    has_avatar: bool,
    offset: usize,
    size: usize,
    data: String,
    has_more: bool,
}

pub struct Picture {
    pub revision: i64,
    pub data: Vec<u8>,
}

impl Transfer {
    pub async fn avatar(&self, target: Avatar, mut revision: i64) -> Result<Picture, String> {
        let mut data = Vec::new();
        let mut request = target.target();
        if let Avatar::User(id) = target {
            request["user"] = json!(id);
        }
        let mut total = None;
        let mut refreshed = false;
        loop {
            request["revision"] = json!(revision);
            request["offset"] = json!(data.len());
            let part: Part = serde_json::from_value(self.rpc("get_avatar", request.clone()).await?)
                .map_err(|_| INVALID)?;
            if !part.has_avatar {
                return Ok(Picture {
                    revision: part.avatar_revision,
                    data: vec![],
                });
            }
            if part.avatar_revision != revision {
                if refreshed || part.avatar_revision < revision {
                    return Err("头像已变更，请刷新".into());
                }
                revision = part.avatar_revision;
                data.clear();
                total = None;
                refreshed = true;
                continue;
            }
            if part.offset != data.len()
                || part.size > MAX_SIZE
                || part.data.len() > 4 * CHUNK.div_ceil(3)
                || total.is_some_and(|size| size != part.size)
            {
                return Err(INVALID.into());
            }
            total = Some(part.size);
            let decoded = STANDARD.decode(&part.data).map_err(|_| INVALID)?;
            if decoded.is_empty() || decoded.len() > CHUNK || data.len() + decoded.len() > part.size
            {
                return Err(INVALID.into());
            }
            data.extend_from_slice(&decoded);
            if part.has_more != (data.len() < part.size)
                || (part.has_more && decoded.len() != CHUNK)
            {
                return Err(INVALID.into());
            }
            if !part.has_more {
                return Ok(Picture { revision, data });
            }
        }
    }

    pub async fn set_avatar(&self, group: Option<i64>, png: &[u8]) -> Result<i64, String> {
        let mut params = json!({});
        if let Some(id) = group {
            params["conversation"] = json!(id);
        }
        self.upload_avatar(params, png).await
    }

    pub async fn set_bot_avatar(&self, bot_id: i64, png: &[u8]) -> Result<i64, String> {
        self.upload_avatar(json!({"bot_id":bot_id}), png).await
    }

    async fn upload_avatar(&self, mut params: Value, png: &[u8]) -> Result<i64, String> {
        if png.is_empty() || png.len() > MAX_SIZE {
            return Err("头像大小无效".into());
        }
        params["size"] = json!(png.len());
        let upload = self.rpc("begin_avatar_upload", params).await?["upload"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or(INVALID)?;
        let result = self.put_avatar(upload, png).await;
        if result.is_err() {
            let _ = self
                .rpc("cancel_avatar_upload", json!({"upload":upload}))
                .await;
        }
        result
    }

    async fn put_avatar(&self, upload: i64, png: &[u8]) -> Result<i64, String> {
        for (index, chunk) in png.chunks(CHUNK).enumerate() {
            let offset = index * CHUNK;
            let reply = self
                .rpc(
                    "upload_avatar_chunk",
                    json!({"upload":upload,"offset":offset,"data":STANDARD.encode(chunk)}),
                )
                .await?;
            if reply["offset"] != offset + chunk.len() {
                return Err(INVALID.into());
            }
        }
        self.rpc("finish_avatar_upload", json!({"upload":upload}))
            .await?["avatar_revision"]
            .as_i64()
            .ok_or(INVALID.into())
    }
}
