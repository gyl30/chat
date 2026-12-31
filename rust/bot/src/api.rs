use anyhow::{Context, Result, ensure};
use clap::Args;
use reqwest::{Client, RequestBuilder, header, multipart::Form, redirect::Policy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{env, path::PathBuf, time::Duration};
use url::Url;

#[derive(Args, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub text: String,
    #[arg(long)]
    #[serde(default)]
    pub markdown: bool,
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<i64>,
    /// 同一消息重试应复用此值
    #[arg(long)]
    #[serde(skip_serializing)]
    pub key: Option<String>,
}

#[derive(Args, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub message_id: i64,
    pub text: String,
    #[arg(long)]
    #[serde(default)]
    pub markdown: bool,
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub path: PathBuf,
    #[arg(long)]
    pub caption: Option<String>,
    #[arg(long)]
    pub reply_to: Option<i64>,
    #[arg(long)]
    pub key: Option<String>,
}

#[derive(Args, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receive {
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub offset: u64,
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    #[schemars(range(max = 30))]
    pub timeout: u8,
}

#[derive(Args, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Typing {
    #[arg(action = clap::ArgAction::Set)]
    pub typing: bool,
}

pub struct Bot {
    client: Client,
    pub endpoint: String,
}

impl Bot {
    pub fn from_env() -> Result<Self> {
        let url = Url::parse(&env::var("CHAT_BOT_URL").context("请设置 CHAT_BOT_URL")?)?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none(),
            "CHAT_BOT_URL 应为不带路径和凭据的 HTTP(S) 根地址"
        );
        let token = env::var("CHAT_BOT_TOKEN").context("请设置 CHAT_BOT_TOKEN")?;
        ensure!(
            !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
            "无效的 CHAT_BOT_TOKEN"
        );
        let mut auth = header::HeaderValue::from_str(&format!("Bearer {token}"))?;
        auth.set_sensitive(true);
        let mut headers = header::HeaderMap::new();
        headers.insert(header::AUTHORIZATION, auth);
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = Client::builder()
            .default_headers(headers)
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(45))
            .build()?;
        Ok(Self {
            client,
            endpoint: format!("{url}api/v1/bot/"),
        })
    }

    pub async fn me(&self) -> Result<Value> {
        response(self.client.get(format!("{}getMe", self.endpoint))).await
    }

    pub async fn receive(&self, input: Receive) -> Result<Value> {
        ensure!(
            input.timeout <= 30 && input.offset <= i64::MAX as u64,
            "offset 或 timeout 超出范围"
        );
        response(
            self.client
                .get(format!("{}getUpdates", self.endpoint))
                .query(&input),
        )
        .await
    }

    pub async fn typing(&self, input: Typing) -> Result<Value> {
        response(
            self.client
                .post(format!("{}sendChatAction", self.endpoint))
                .json(&input),
        )
        .await
    }

    pub async fn send(&self, input: Message) -> Result<Value> {
        let req = self
            .client
            .post(format!("{}sendMessage", self.endpoint))
            .json(&input);
        publish(req, input.key).await
    }

    pub async fn edit(&self, input: Edit) -> Result<Value> {
        let req = self
            .client
            .post(format!("{}editMessage", self.endpoint))
            .json(&input);
        publish(req, None).await
    }

    pub async fn photo(&self, upload: Upload) -> Result<Value> {
        self.upload("sendPhoto", "image", upload).await
    }

    pub async fn file(&self, upload: Upload) -> Result<Value> {
        self.upload("sendDocument", "file", upload).await
    }

    async fn upload(&self, method: &str, field: &'static str, upload: Upload) -> Result<Value> {
        ensure!(upload.path.is_file(), "附件必须是普通文件");
        let mut form = Form::new().file(field, &upload.path).await?;
        if let Some(caption) = upload.caption {
            form = form.text("caption", caption);
        }
        if let Some(id) = upload.reply_to {
            form = form.text("reply_to", id.to_string());
        }
        let req = self
            .client
            .post(format!("{}{method}", self.endpoint))
            .multipart(form)
            .timeout(Duration::from_secs(1800));
        publish(req, upload.key).await
    }
}

async fn publish(mut req: RequestBuilder, key: Option<String>) -> Result<Value> {
    if let Some(key) = key {
        ensure!(
            (1..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic()),
            "无效的 Idempotency-Key"
        );
        req = req.header("Idempotency-Key", key);
    }
    let data = response(req).await?;
    ensure!(
        data["message_id"].as_u64().is_some_and(|id| id > 0),
        "无效的消息回执"
    );
    Ok(data)
}

async fn response(req: RequestBuilder) -> Result<Value> {
    let mut res = req.send().await?.error_for_status()?;
    ensure!(res.status().is_success(), "Bot API 返回 {}", res.status());
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= 8 * 1024 * 1024,
            "Bot API 响应过大"
        );
        data.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&data)?;
    ensure!(value["ok"] == true, "Bot API 返回失败");
    Ok(value)
}
