mod api;
mod bridge;
mod hook;
mod mcp;

use anyhow::Result;
use api::{Bot, Edit, Message, Receive, Typing, Upload};
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "使用 CHAT_BOT_URL 和 CHAT_BOT_TOKEN 收发 Bot 私聊消息"
)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 查看当前机器人身份
    Me,
    /// 发送文字
    Send(Message),
    /// 替换机器人已发送的文字
    Edit(Edit),
    /// 上传 PNG 或 JPEG
    Photo(Upload),
    /// 发送文件
    File(Upload),
    /// 读取用户消息，offset 含边界
    Receive(Receive),
    /// 显示或清除正在输入状态
    Typing(Typing),
    /// 从 stdin 读取阶段事件或 Claude Code 和 Codex 的 Stop JSON
    Hook,
    /// 在标准输入输出上提供 MCP 工具
    Mcp {
        /// 仅允许发送该目录内的附件，默认关闭附件工具
        #[arg(long)]
        attachments_dir: Option<PathBuf>,
    },
    /// 按本地配置转发用户消息给 Agent
    Bridge {
        config: PathBuf,
        /// 仅处理当前一页
        #[arg(long)]
        once: bool,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let bot = Bot::from_env()?;
    let result = match cli.command {
        Action::Me => bot.me().await?,
        Action::Send(input) => bot.send(input).await?,
        Action::Edit(input) => bot.edit(input).await?,
        Action::Photo(upload) => bot.photo(upload).await?,
        Action::File(upload) => bot.file(upload).await?,
        Action::Receive(input) => bot.receive(input).await?,
        Action::Typing(input) => bot.typing(input).await?,
        Action::Hook => hook::report(&bot).await?,
        Action::Mcp { attachments_dir } => return mcp::serve(&bot, attachments_dir).await,
        Action::Bridge { config, once } => return bridge::run(&bot, &config, once).await,
    };
    println!("{result}");
    Ok(())
}
