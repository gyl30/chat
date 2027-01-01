use anyhow::{Context, Result};
use chat_bot::{Bot, Edit, Message, Receive, Scope};
use clap::Parser;

#[derive(Parser)]
#[command(about = "回复一条消息，打印下次接收的 offset")]
struct Args {
    #[arg(long, default_value_t = 0)]
    offset: u64,
    #[arg(long, help = "同时处理授权群组和附件")]
    all: bool,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let bot = Bot::from_env()?;
    let page = bot
        .receive(Receive {
            offset: args.offset,
            timeout: 25,
            scope: args.all.then_some(Scope::All),
        })
        .await?;
    let updates = page["updates"].as_array().context("无效的消息列表")?;
    let Some(item) = updates.first() else {
        println!("{}", args.offset);
        return Ok(());
    };
    let update = item["update_id"].as_i64().context("缺少更新 ID")?;
    let message = &item["message"];
    let conversation = if args.all {
        Some(message["conversation"].as_i64().context("缺少会话 ID")?)
    } else {
        None
    };
    let receipt = bot
        .send(Message {
            conversation,
            reply_to: Some(message["id"].as_i64().context("缺少消息 ID")?),
            key: Some(format!("example-reply-{update}")),
            ..Message::new("已收到")
        })
        .await?;
    let id = receipt["message_id"].as_i64().context("缺少回执 ID")?;
    bot.edit(Edit {
        conversation,
        ..Edit::new(id, "处理完成")
    })
    .await?;
    println!("{}", update + 1);
    Ok(())
}
