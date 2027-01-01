mod bridge;
mod hook;
mod mcp;

use anyhow::Result;
use api::{Bot, Edit, GetFile, Message, Receive, Typing, Upload};
use chat_bot as api;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "使用 CHAT_BOT_URL 和 CHAT_BOT_TOKEN 收发 Bot 消息")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// 查看当前机器人身份
    Me,
    /// 检查桥接心跳，指定 --notify 后对同一次离线只提醒所有者一次
    Watch {
        #[arg(long)]
        notify: bool,
    },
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
    /// 获取附件短期下载地址，不自动下载
    GetFile(GetFile),
    /// 显示或清除正在输入状态
    Typing(Typing),
    /// 从 stdin 读取阶段事件或 Claude Code 和 Codex 的 Stop JSON
    Hook {
        /// 指定已授权会话，默认私聊
        #[arg(long)]
        conversation: Option<i64>,
    },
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
        Action::Watch { notify } => bridge::watch(&bot, notify).await?,
        Action::Send(input) => bot.send(input).await?,
        Action::Edit(input) => bot.edit(input).await?,
        Action::Photo(upload) => bot.photo(upload).await?,
        Action::File(upload) => bot.file(upload).await?,
        Action::Receive(input) => bot.receive(input).await?,
        Action::Typing(input) => bot.typing(input).await?,
        Action::GetFile(input) => bot.get_file(input).await?,
        Action::Hook { conversation } => hook::report(&bot, conversation).await?,
        Action::Mcp { attachments_dir } => return mcp::serve(&bot, attachments_dir).await,
        Action::Bridge { config, once } => return bridge::run(&bot, &config, once).await,
    };
    println!("{result}");
    Ok(())
}
