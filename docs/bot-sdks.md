# 用 Python 或 Rust 接入机器人

两个 SDK 都调用[机器人 HTTP API](../rust/bot/API.md)。Python 3.10 及以上可直接导入单文件模块，运行时只用标准库。Rust 的 `chat-bot` 包同时提供异步库和[命令行工具](../rust/bot/README.md)。

## 回复第一条私聊

在客户端「设置 → 机器人」中创建测试机器人，开启接收消息。向它发送一条文字。在仓库根目录打开 Bash，用自己的服务器根地址替换示例地址。

```bash
set +x
export CHAT_BOT_URL=http://127.0.0.1:18080
read -rsp 'Bot Token: ' CHAT_BOT_TOKEN
printf '\n'
export CHAT_BOT_TOKEN
```

选择一个示例运行。它会从最早一条可见的私聊文字开始，引用原消息回复「已收到」，随后把回复编辑成「处理完成」。每次只处理一条。没有消息时最多等待 25 秒。

```bash
PYTHONPATH=python python3 python/examples/reply.py
```

```bash
cargo run --locked -p chat-bot --example reply
```

终端输出下一次接收的 `offset`。例如输出 103 时，下一次用 `--offset 103`。超时会输出原值。两个示例共享同一套幂等键，可交替运行。

在[机器人管理](bot-management.md)中授权群组接收和发送，向群里发送「@别名 开始」。选择下面一条命令，替换偏移量。加上 `--all` 后会同时接收私聊、授权群组和附件，回复发回原会话。示例不会下载附件或执行收到的指令。

```bash
PYTHONPATH=python python3 python/examples/reply.py --all --offset 103
cargo run --locked -p chat-bot --example reply -- --all --offset 103
```

完成测试后执行 `unset CHAT_BOT_TOKEN`。远程访问建议使用 HTTPS。不要将密钥写进代码、日志或命令行参数。

## 在自己的程序中调用

Python 项目可复制 [chat_bot.py](../python/chat_bot.py)，也可在虚拟环境执行 `python3 -m pip install ./python`。方法同步执行，返回完整的 JSON 字典。异步应用可用 `asyncio.to_thread` 调用。也可以用 `Bot(url, token)` 显式初始化。

```python
from chat_bot import Bot

bot = Bot.from_env()
receipt = bot.send("**构建中**", markdown=True, key="build-824")
bot.edit(receipt["message_id"], "构建完成")
bot.file("report.txt", caption="测试报告", reply_to=receipt["message_id"], key="report-824")
```

Rust 项目在 `Cargo.toml` 中添加本地路径依赖，将路径换成实际的仓库位置。

```toml
[dependencies]
chat-bot = { path = "../chat/rust/bot" }
anyhow = "1"
tokio = { version = "1", features = ["macros", "rt"] }
```

在 Tokio 运行时中调用。也可以用 `Bot::new(url, token)?` 显式初始化。成功结果为完整的 `serde_json::Value`。下面的示例与 Python 示例使用相同事件 ID，运行前请准备好 `report.txt` 并开启机器人附件权限。

```rust
use anyhow::{Context, Result};
use chat_bot::{Bot, Edit, Message, Upload};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let bot = Bot::from_env()?;
    let receipt = bot.send(Message {
        markdown: true,
        key: Some("build-824".into()),
        ..Message::new("**构建中**")
    }).await?;
    let id = receipt["message_id"].as_i64().context("回执缺少消息 ID")?;
    bot.edit(Edit::new(id, "构建完成")).await?;
    bot.file(Upload {
        caption: Some("测试报告".into()),
        reply_to: Some(id),
        key: Some("report-824".into()),
        ..Upload::new("report.txt")
    }).await?;
    Ok(())
}
```

## 调用约定

| 操作 | Python | Rust，请对每个调用使用 `.await?` |
| --- | --- | --- |
| 查看身份 | `bot.me()` | `bot.me()` |
| 私聊接收 | `bot.receive(offset=103, timeout=25)` | `bot.receive(Receive { offset: 103, timeout: 25, ..Receive::default() })` |
| 扩展接收 | 传入 `scope="all"` | 设置 `scope: Some(Scope::All)` |
| 发送文字 | `bot.send("开始")` | `bot.send(Message::new("开始"))` |
| 编辑自己的文字 | `bot.edit(id, "完成")` | `bot.edit(Edit::new(id, "完成"))` |
| 上传 PNG 或 JPEG | `bot.photo(path)` | `bot.photo(Upload::new(path))` |
| 上传文件 | `bot.file(path)` | `bot.file(Upload::new(path))` |
| 获取附件临时链接 | `bot.get_file(id)` | `bot.get_file(GetFile { message_id: id })` |
| 显示输入状态 | `bot.typing(True)` | `bot.typing(Typing { typing: true, conversation: None })` |

- 发送、编辑、上传和输入状态默认使用所有者私聊。指定会话时 Python 传 `conversation=room`，Rust 设置 `conversation: Some(room)`。频道只支持发布与编辑等已授权操作。引用消息时设置同一会话内的 `reply_to`。
- 接收范围包含 `offset`，每页最多 50 条。每条处理成功后再保存 `update_id + 1`。按机器人、服务地址和接收范围分开保存。输入状态传入 false 可主动清除。
- 下载附件时用独立的无凭据请求访问 `url`，按返回的 `size` 和 `checksum` 校验文件长度和 SHA-256。不要记录临时链接。
- Python 的 `BotError` 和 Rust 的 `chat_bot::BotError` 提供 HTTP 状态 `status` 和可选错误码 `code`。Rust 在 `Err(error)` 分支用 `error.downcast_ref::<chat_bot::BotError>()` 取出。网络失败可能没有 HTTP 状态。Python 的网络异常包括 `OSError` 和 `http.client.HTTPException`。
- SDK 不自动重试业务请求。遇到超时、429 或临时服务故障时，限制次数并逐次延长等待。文字、图片、文件的同一事件重试要复用原密钥、原 `key` 和相同负载。新事件换新键，使用 1 到 128 个不含空格的可打印 ASCII 字符。401 检查密钥，403 检查权限，409 核对键是否已用于其他内容。

## 本地验证

先运行 SDK 测试，再用[验收脚本](../ops/acceptance/bot_sdks.py)启动临时服务。验收脚本依赖 Python 的 `websockets`。设置 `SILO_BIN` 并安装 `boto3` 后还会验证附件。服务端与示例二进制可用 `CHAT_TEST_SERVER` 和 `CHAT_BOT_EXAMPLE` 指定。

```bash
python3 -m unittest discover -s python
cargo test --locked -p chat-bot
cargo build --locked -p chat-bot --example reply
CHAT_TEST_SERVER=build/server python3 ops/acceptance/bot_sdks.py
CHAT_TEST_SERVER=target/debug/chat-server python3 ops/acceptance/bot_sdks.py
```
