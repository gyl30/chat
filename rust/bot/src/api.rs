use anyhow::{Context, Result, ensure};
use clap::Args;
use reqwest::{Client, RequestBuilder, header, multipart::Form, redirect::Policy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{env, fmt, path::PathBuf, time::Duration};
use url::Url;

#[derive(Args, Clone, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    /// 已授权会话 ID，默认使用所有者私聊
    #[arg(long)]
    #[serde(skip_serializing)]
    #[schemars(range(min = 1))]
    pub conversation: Option<i64>,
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

#[derive(Args, Clone, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    /// 已授权会话 ID，默认使用所有者私聊
    #[arg(long)]
    #[serde(skip_serializing)]
    #[schemars(range(min = 1))]
    pub conversation: Option<i64>,
    pub message_id: i64,
    pub text: String,
    #[arg(long)]
    #[serde(default)]
    pub markdown: bool,
}

#[derive(Args, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    /// 已授权会话 ID，默认使用所有者私聊
    #[arg(long)]
    #[schemars(range(min = 1))]
    pub conversation: Option<i64>,
    pub path: PathBuf,
    #[arg(long)]
    pub caption: Option<String>,
    #[arg(long)]
    pub reply_to: Option<i64>,
    #[arg(long)]
    pub key: Option<String>,
}

#[derive(Args, Clone, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GetFile {
    #[schemars(range(min = 1))]
    pub message_id: i64,
}

#[derive(Clone, Copy, Deserialize, JsonSchema, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    All,
}

#[derive(Args, Clone, Default, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Receive {
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    pub offset: u64,
    #[arg(long, default_value_t = 0)]
    #[serde(default)]
    #[schemars(range(max = 30))]
    pub timeout: u8,
    /// all 同时接收私聊和已授权群组，包含附件信息
    #[arg(long)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
}

#[derive(Args, Clone, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Typing {
    /// 已授权会话 ID，默认使用所有者私聊
    #[arg(long)]
    #[serde(skip_serializing)]
    #[schemars(range(min = 1))]
    pub conversation: Option<i64>,
    #[arg(action = clap::ArgAction::Set)]
    pub typing: bool,
}

impl Message {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            conversation: None,
            markdown: false,
            reply_to: None,
            key: None,
        }
    }
}

impl Edit {
    pub fn new(message_id: i64, text: impl Into<String>) -> Self {
        Self {
            message_id,
            text: text.into(),
            conversation: None,
            markdown: false,
        }
    }
}

impl Upload {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            conversation: None,
            caption: None,
            reply_to: None,
            key: None,
        }
    }
}

#[derive(Debug)]
pub struct BotError {
    pub status: u16,
    pub code: Option<String>,
}

impl fmt::Display for BotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bot API 请求失败，HTTP {}", self.status)
    }
}

impl std::error::Error for BotError {}

#[derive(Clone)]
pub struct Bot {
    client: Client,
    endpoint: String,
}

impl Bot {
    pub fn from_env() -> Result<Self> {
        Self::new(
            &env::var("CHAT_BOT_URL").context("请设置 CHAT_BOT_URL")?,
            &env::var("CHAT_BOT_TOKEN").context("请设置 CHAT_BOT_TOKEN")?,
        )
    }

    pub fn new(url: &str, token: &str) -> Result<Self> {
        let url = Url::parse(url)?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none(),
            "CHAT_BOT_URL 应为不带路径和凭据的 HTTP(S) 根地址"
        );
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

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub async fn me(&self) -> Result<Value> {
        response(self.client.get(format!("{}getMe", self.endpoint))).await
    }

    pub async fn report_state(&self, tasks: &[Value]) -> Result<Value> {
        response(
            self.post("setAgentState", None)?
                .json(&serde_json::json!({"tasks":tasks})),
        )
        .await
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

    pub async fn get_file(&self, input: GetFile) -> Result<Value> {
        ensure!(input.message_id > 0, "无效的消息 ID");
        response(
            self.client
                .get(format!("{}getFile", self.endpoint))
                .query(&input),
        )
        .await
    }

    fn post(&self, method: &str, conversation: Option<i64>) -> Result<RequestBuilder> {
        let mut request = self.client.post(format!("{}{method}", self.endpoint));
        if let Some(id) = conversation {
            ensure!(id > 0, "会话 ID 必须是正整数");
            request = request.header("X-Chat-Conversation", id);
        }
        Ok(request)
    }

    pub async fn typing(&self, input: Typing) -> Result<Value> {
        response(
            self.post("sendChatAction", input.conversation)?
                .json(&input),
        )
        .await
    }

    pub async fn send(&self, input: Message) -> Result<Value> {
        let req = self.post("sendMessage", input.conversation)?.json(&input);
        publish(req, input.key).await
    }

    pub async fn edit(&self, input: Edit) -> Result<Value> {
        let req = self.post("editMessage", input.conversation)?.json(&input);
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
            .post(method, upload.conversation)?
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
    let mut res = req.send().await?;
    let status = res.status();
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        ensure!(
            data.len() + chunk.len() <= 8 * 1024 * 1024,
            "Bot API 响应过大"
        );
        data.extend_from_slice(&chunk);
    }
    let parsed = serde_json::from_slice::<Value>(&data);
    if !status.is_success() || parsed.as_ref().is_ok_and(|v| v["ok"] != true) {
        let error = BotError {
            status: status.as_u16(),
            code: parsed
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from)),
        };
        return Err(match res.error_for_status_ref() {
            Err(source) => anyhow::Error::new(source).context(error),
            Ok(_) => error.into(),
        });
    }
    Ok(parsed?)
}
