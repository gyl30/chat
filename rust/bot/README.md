# 用 chat-bot 接入 Agent

`chat-bot` 默认和当前 Bot 的所有者私聊，也能在授权群组和频道发布消息。只要阶段汇报，使用命令行或 Hook 即可。要让人从手机追加任务，在 Agent 机器上运行 `bridge`。需要模型主动调用工具时再接 MCP。

## 首次连接

1. 在升级后的 iOS、Qt 或 Rust Iced 客户端打开「设置 → 机器人」，创建机器人并复制密钥。只汇报时可关闭接收消息，发送截图或文件需要开启附件权限。其他语言可以直接使用 [HTTP API](API.md)。
2. 在仓库根目录构建工具。下面的 Bash 示例只读入 Bot 密钥，不会将它写进命令历史。

```bash
cargo build --locked --release -p chat-bot
export PATH="$PWD/target/release:$PATH"
export CHAT_BOT_URL=http://100.90.77.1:18080
read -rsp 'Bot Token: ' CHAT_BOT_TOKEN
printf '\n'
export CHAT_BOT_TOKEN
chat-bot me
```

3. 核对返回的 `bot.id`、`bot.name` 和 `bot.conversation`。下面的发送命令会实际发到这个私聊。

服务地址填根 URL。工具直连并拒绝重定向。示例的 HTTP 地址仅用于现有 Tailscale 内网。长期运行时用本机凭据管理器给进程注入环境变量。不要把 Token 放进项目、聊天、命令行参数或 MCP 配置。试用后执行 `unset CHAT_BOT_TOKEN`。

## 发消息和读取回复

```bash
chat-bot send --markdown --key build-824-start '**开始构建**'
chat-bot edit 102 --markdown '**构建完成**'
chat-bot photo ./preview.png --caption '界面预览' --reply-to 102 --key build-824-preview
chat-bot file ./report.txt --caption '测试结果' --key build-824-report
chat-bot typing true
chat-bot receive --offset 0 --timeout 25
chat-bot typing false
```

- 将 `102` 换成首次发送返回的 `message_id`。编辑时指定完整新正文，需要 Markdown 时再次加 `--markdown`。
- `--key` 对应 `Idempotency-Key`。新消息换新值，重试时保持同一密钥、事件 ID 和相同内容。更换 Bot 密钥后无法跨密钥去重。
- `receive` 默认仅返回所有者发来的未删除文字。`offset` 包含边界，处理成功后下次用最后一项的 `update_id + 1`。空列表保留原位置。`timeout` 为 0 到 30 秒。
- `photo` 和 `file` 依赖服务端对象存储。图片使用 PNG 或 JPEG。命令失败返回非零退出码，错误写入标准错误流。

### 群组、频道与附件

先为 Bot 配置目标授权。给 `send`、`edit`、`file`、`photo`、`typing`、`hook` 加 `--conversation 会话ID`，MCP 工具传整数 `conversation`。Hook 只从命令行取得目标，输入事件中的同名字段无效。两个不同目标应使用不同的发布键。

```bash
chat-bot send --conversation 42 --markdown --key build-824-room42 '构建完成'
chat-bot receive --scope all --offset 0
chat-bot get-file 123
```

`scope=all`（MCP 的 `chat_get_updates` 同名参数）同时读取私聊和已授权群组。群内用 `@别名` 开头或回复 Bot 消息。附件只含元数据，显式执行 `get-file` 或调用 `chat_get_file` 并传 `message_id` 才会取得短期下载链接。工具不会下载文件。不要共享链接或把机器人密钥随下载请求发送。

## 自动汇报

在 CI 或 Agent 的阶段结束回调中，把单个 JSON 对象写入 `chat-bot hook` 的标准输入。`event_id` 用作发布去重键。后续事件带上 `message_id` 可以原地更新进度。

```bash
printf '%s\n' '{"event_id":"job-17-test","stage":"测试","summary":"单元测试已通过"}' | chat-bot hook
printf '%s\n' '{"event_id":"job-17-done","stage":"完成","summary":"可以安装","message_id":102}' | chat-bot hook
```

也可把下面的 `Stop` 回调合并到 [Codex Hooks](https://developers.openai.com/codex/hooks/) 或 [Claude Code Hooks](https://code.claude.com/docs/en/hooks) 的用户配置。替换可执行文件路径，在支持 Hook 的宿主中检查启用状态。

```json
{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {"type":"command","command":"/opt/chat/bin/chat-bot hook"}
        ]
      }
    ]
  }
}
```

工具仅转发 `last_assistant_message`，不会读取会话文件。没有正文时跳过。`Stop` 会把整条最终答复发给 Bot 所有者，含有私密内容的项目只使用显式阶段汇报。启用下文的 Codex 桥接后不要对相同会话重复配置汇报。

## MCP 标准输入输出

在 MCP 客户端注册本地命令 `chat-bot mcp`，让宿主向该子进程提供上文的环境变量。以 Codex 的配置为例，路径按实际安装位置填写。

```toml
[mcp_servers.chat]
command = "/opt/chat/bin/chat-bot"
args = ["mcp"]
env_vars = ["CHAT_BOT_URL", "CHAT_BOT_TOKEN"]
```

工具使用 [MCP 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/server/tools) 的 JSON-RPC 行协议。默认提供 `chat_send_message`、`chat_update_message`、`chat_send_action` 和 `chat_get_updates`。例如给 `chat_send_message` 传入 `{"text":"测试通过","key":"run-42-tests"}`。

需要附件时，将参数改为 `["mcp","--attachments-dir","/srv/agent/exports"]`。只把允许发布的文件放进这个专用目录。新增的 `chat_send_photo` 和 `chat_send_file` 使用目录内的相对路径，例如 `{"path":"report.pdf","caption":"结果"}`。

## 在手机上给 Agent 发消息

先用回显程序验证双向通路。以下 Linux 示例将配置和状态保存在个人目录，不改项目文件。

```bash
umask 077
mkdir -p "$HOME/.local/state/chat-bot"
cfg="$HOME/.local/state/chat-bot/echo.json"
cat >"$cfg" <<JSON
{
  "state":"$HOME/.local/state/chat-bot/echo-state.json",
  "default":"echo",
  "sessions":{"echo":{"program":"/bin/cat"}}
}
JSON
chat-bot bridge "$cfg"
```

启动后从 Chat 私聊发送 `/sessions` 查看目标，发送 `@echo 你好` 应收到引用回复 `你好`。按 Ctrl+C 停止。需要常驻时，将同一命令交给本机进程管理器，保持同一份状态文件。

下面的独立配置把普通消息送到 Codex，把 `@review 请检查测试结果` 送到另一个本地程序。程序路径和工作目录必须为绝对路径。

```json
{
  "state": "/home/alice/.local/state/chat-bot/work.json",
  "default": "dev",
  "sessions": {
    "dev": {
      "adapter": "codex",
      "program": "/opt/bin/codex",
      "cwd": "/home/alice/src/chat",
      "timeout_seconds": 600
    },
    "review": {
      "program": "/opt/bin/review-agent",
      "args": ["--stdin"],
      "cwd": "/home/alice/src/chat"
    }
  }
}
```

- `codex` 使用 [Codex 非交互模式](https://developers.openai.com/codex/noninteractive/)，传入 `--sandbox read-only --json`，只回传最终答复。首次执行创建会话，后续按本地记录的线程 ID 调用 `exec resume`。已有独立线程可在该会话配置中提供 `thread_id`。请勿与其他客户端同时操作同一线程。它不会向正在执行的回合强行插话。
- 默认适配器 `text` 每次启动一个子进程。消息原文走标准输入，标准输出必须是 UTF-8 最终答复，成功返回 0。程序可用 `CHAT_SESSION` 区分会话、`CHAT_UPDATE_ID` 去重。用户消息不会拼接到命令行。只配置本机信任的程序，禁止把消息作为脚本执行。
- 子进程不继承 Bot Token。只保留用户目录、路径、区域和 Codex 配置目录等必要环境变量。需要事先在本机完成 Agent 登录。该工具不会替任意本地程序提供沙箱。使用独立的低权限运行账户，保留人工授权。
- 本机程序单次默认限时 300 秒，子进程输出最多 4 MiB，最终答复经 JSON 转义后最多 60 KiB。

### 管理任务

在 Qt 或 Rust 桌面端打开 Bot 私聊，输入 `/` 查看指令。群里先输入 `@别名 /`，也可以回复 Bot 的消息并输入 `/`。继续输入可以筛选指令，仅剩一项时按 Tab 补全，或直接点击候选项。补全后可以填写任务号，按发送才会执行。审批和拒绝只出现在私聊中。使用自定义 Bot 时，实际可用指令由它的服务程序决定。

任务号采用接收消息的 `update_id`。常驻模式在子进程执行期间继续接收命令。按消息 ID 顺序串行执行可运行的任务，跳过待审批项。最多保留 64 项待办和 64 项近期结果。

- `/help` 查看指令，`/sessions` 列出当前可用的会话。
- `/health` 查看待审批、排队、运行和近期失败的任务数，以及待审批编号。所有者私聊显示全部任务，群内只统计发起人自己在本群的任务。
- `/status` 查看自己在当前聊天的最近任务，`/status 123` 指定任务。
- `/cancel 123` 取消待审批、排队中或运行中的任务。省略编号时选最近一个活跃任务。它会停止本机直接子进程或中断等待回调，无法撤销已经产生的副作用、外部任务或派生进程。
- `/retry 123` 使用原输入重新排队一次，新的命令消息 ID 成为新任务号。仅限失败、超时、中断或已取消的任务，省略编号时选最近一条可重试任务。重试前先确认外部任务的实际状态。
- 对 `text` 会话显式配置 `"stream":true`，程序启动后先发状态，执行中每秒至多更新一次，结束后原地替换为最终结果。仅在标准输出可直接公开时开启。Codex 适配器的过程事件不会公开。

### 启用执行审批

在需要确认的会话中加入 `"require_approval":true`。本机程序和回调都支持此选项。未配置的会话继续直接执行。

```json
{
  "state": "/home/alice/.local/state/chat-bot/approval.json",
  "default": "review",
  "sessions": {
    "review": {"program": "/bin/cat", "require_approval": true, "timeout_seconds": 60}
  }
}
```

1. 向 Bot 发送任务。发起人会收到带任务号的待审批通知。群内发起时，Bot 另向所有者私聊发送群号、发起人 ID 和原消息 ID，群消息正文留在原群。
2. 所有者核对原消息后，在 Bot 私聊发送 `/approve 123` 或 `/reject 123`。把 123 换成实际任务号。私聊发起的任务也要审批。群内不能批准或拒绝任务。
3. 批准后，桥接程序在原聊天返回结果。拒绝后不能重试该任务。取消或失败后用 `/retry` 重新提交，需要按新编号再次审批。

重启后，待审批项继续等待，已批准且尚未启动的任务可以执行。重复审批不会再次启动任务。若撤销群内授权，重启会丢弃相应的任务与待发送通知。

### 超时和调用日志

每个会话可用 `timeout_seconds` 设置 1 到 86400 秒的执行时限。超时会终止直接子进程或停止等待回调。程序、回调失败和超时会在原聊天提示原因及重试入口。重试前确认外部操作的实际结果。

桥接程序把审批、启动、完成、取消、超时和失败等事件写入标准错误流。每个任务事件占一行 JSON，按 `event` 为 `bridge_task` 筛选。用 `task_id` 跟踪一次调用，用 `source_id` 关联原任务及重试。事件只记录这两个编号、事件名、Unix 毫秒时间戳 `timestamp_ms` 和状态 `phase`。任务输入、回复、密钥和回调地址不会写入任务事件。

### 受限的群组任务与本机回调

默认只接收所有者私聊。下面的示例只允许群 42 的用户 7 和 8 使用 `echo` 或 `notify`。用 `@build_bot @notify 请检查构建` 指定会话，或回复 Bot 并输入 `/status`。群消息与结果对全群可见，只有发起人能在原聊天管理自己的任务。频道只用于发布。

```json
{
  "state": "/home/alice/.local/state/chat-bot/team.json",
  "default": "echo",
  "sessions": {
    "echo": {"program": "/bin/cat"},
    "notify": {"webhook": "http://127.0.0.1:9080/tasks"}
  },
  "groups": {"42": {"users": [7, 8], "sessions": ["echo", "notify"]}}
}
```

群组按会话 ID、发送者 ID 和本地会话名分别保存线程。预设的 Codex `thread_id` 只用于私聊。自定义程序请用 `CHAT_CONTEXT` 隔离状态，用 `CHAT_CONVERSATION` 获取会话 ID，群组另有 `CHAT_SENDER`。配置群组、回调或顶层 `"attachments":true` 会开启扩展接收，附件元数据通过 `CHAT_ATTACHMENT` 传入，`CHAT_MESSAGE_ID` 为原消息 ID。不会自动下载或执行附件。

回调仅接受管理员配置的本机回环 IP 地址，直连、禁用重定向，默认超时 30 秒。每个任务发送一次 JSON POST，携带 `Idempotency-Key: bridge-任务号`，不携带 Bot 凭据。示例请求体如下。

```json
{"update_id":123,"message_id":123,"conversation":42,"sender":7,"session":"notify","text":"请检查构建","attachment":null}
```

私聊中 `sender` 为 null。重试时 `message_id` 仍指向原始请求。成功时回调返回 2xx 和 `{"text":"已完成"}`，或返回空正文，由桥接工具回复已转交。回调应检查输入并自行去重，不要将用户消息当作命令执行。

### 重启和补收消息

首次运行默认跳过既有消息，避免执行历史对话。如确定要处理积压，在首次运行的配置顶层加入 `"offset":0`，或填写明确的起始 ID。`--once` 读取一页并处理已入队的任务后退出，期间不监听后续取消命令。

同一 Bot 只运行一个消费者。`state` 必须为独占的绝对文件路径，和配置文件分开。它保存偏移量、线程 ID、未完成或可重试任务的输入及待发送结果。不要把它放进 MCP 附件目录、版本库或 Agent 的工作树。

发送失败后重启会重试已保存的答复。执行期间进程中断时，重启会提示结果未知，避免重复执行。密钥撤销、权限变化等永久错误需要先修复配置。执行外部副作用之前，接入程序仍应自行确认和去重。

如果回复时原消息已撤回，桥接程序会核对原消息并跳过失去引用目标的答复，继续处理下一条。撤回消息无法中止已经启动的程序，也无法回滚已执行的操作。
