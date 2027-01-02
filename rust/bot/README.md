# 用 chat-bot 接入 Agent

`chat-bot` 默认和当前 Bot 的所有者私聊，也能在授权群组和频道发布消息。只要阶段汇报，使用命令行或 Hook 即可。要让人从手机追加任务，在 Agent 机器上运行 `bridge`。需要模型主动调用工具时再接 MCP。

需要自动编译、测试、修复、审查和交付源码时，参阅 [开发 Runner 配置与验收](../../ops/runner/README.md)。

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

`scope=all`（MCP 的 `chat_get_updates` 同名参数）同时读取私聊和已授权群组。群内用一个或多个 `@别名` 开头，或回复 Bot 消息。附件只含元数据，显式执行 `get-file` 或调用 `chat_get_file` 并传 `message_id` 才会取得短期下载链接。工具不会下载文件。不要共享链接或把机器人密钥随下载请求发送。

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

工具使用 [MCP 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/server/tools) 的 JSON-RPC 行协议。默认提供 `chat_get_me`、`chat_send_message`、`chat_update_message`、`chat_send_action`、`chat_get_file` 和 `chat_get_updates`。先用 `chat_get_me {}` 检查身份、目标和权限。返回的 `local_uploads` 表示本机是否启用了上传工具。例如给 `chat_send_message` 传入 `{"text":"测试通过","key":"run-42-tests"}`。

需要附件时，将参数改为 `["mcp","--attachments-dir","/srv/agent/exports"]`。只把允许发布的文件放进这个专用目录。新增的 `chat_send_photo` 和 `chat_send_file` 使用目录内的相对路径，例如 `{"path":"report.pdf","caption":"结果"}`。

将仓库中的 [chat-agent](../../skills/chat-agent/SKILL.md) 目录复制到宿主的技能目录即可复用操作指南。例如在 Codex 中使用 `cp -R skills/chat-agent ~/.codex/skills/`。技能只提供操作说明，凭据仍由宿主传入。只需汇报进度时用 Hook。需要交互收发时启用 MCP。需要用户从 Chat 主动分派任务时运行 bridge，同一个 Bot 只安排一个任务消费者。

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

- `codex` 使用 [Codex 非交互模式](https://developers.openai.com/codex/noninteractive/)，传入 `--sandbox read-only --json`，默认只回传最终答复。首次执行创建会话，后续按本地记录的线程 ID 调用 `exec resume`。已有独立线程可在该会话配置中提供 `thread_id`。请勿与其他客户端同时操作同一线程。它不会向正在执行的回合强行插话。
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
- 在 `codex`、`claude` 或 `text` 会话设置 `"stream":true` 后，bridge 每秒至多编辑一次进度消息，结束时原地显示结果。Codex 展示已完成的公开助手消息，Claude Code 展示公开文字增量。模型的工具事件、思考块和原始 JSON 不进入聊天。`text` 会把标准输出发到聊天，只在输出可公开时开启。
- 桌面和 iOS 将执行中的多次编辑合并为一次结果提醒。仍遵守会话静音和已读设置。审批、失败和需要补充信息的提示会保留。

### 新建和恢复上下文

1. 发送 `/new 设计` 新建并切换到独立上下文。用 `/contexts` 查看当前名称和可切换的上下文。
2. 用 `/switch main` 回到默认上下文，再用 `/switch 设计` 恢复。切换只影响随后新发的任务。继续、交接和重试会沿用原任务的上下文。
3. 用 `/forget 设计` 移除本地关联。该操作保留聊天记录和模型端历史。有未完成任务时先处理或取消。重新创建同名上下文会获得新的标识。

每个 Bot 的私聊、不同群和同一群里的不同发起人分别保存选择。每处最多新建 32 个名称。名称限 1 至 32 个字母、汉字、数字、下划线或短横线。群内指令加上目标前缀，如 `@alpha /new 设计`。每个模型会话独立保存线程 ID。普通程序和回调分别通过 `CHAT_CONTEXT` 和 `context` 取得隔离标识，历史由程序自行保存。

## 群内同时指派多个 Agent

先升级服务端和所有参与的 bridge。每个 Agent 使用独立的 Bot、密钥、状态文件和 bridge 进程。给每个 Bot 开通本群收发权限，在各自的 `groups` 中允许发起人的用户 ID 和所需会话。先启动 bridge，再发送任务。

需要自动汇总时，给每个参与者和汇总者都配置 `"report_state":true`。在一条消息中先点名全部参与者和汇总者，再写 `/auto`、不带 `@` 的汇总者别名和任务。别名与指令之间用空格分隔。

```text
@alpha @beta @lead /auto lead alpha 检查接口，beta 复核测试，lead 汇总需要修正的问题。
```

`lead` 等待其余 1 到 8 个 Agent 各自上报完成并发出最终答复。进度、待审批和追问不会提前触发汇总。补充信息或重试成功后，最终结果仍归到同一条原消息。等待期间可处理其他任务，重启后继续等待。30 分钟后答复仍不齐会提示超时。发起人也可用 `@lead /cancel 任务号` 停止等待。所有参与者均需升级，旧版 bridge 可能把新指令当作普通任务。

需要手动选择汇总时机或交接时，按下面的步骤操作。

1. 在群里发 `@alpha @beta 分别检查方案的风险`。两个 Agent 可并行执行，分别引用同一条消息回复。重复写 `@alpha` 只执行一次。各自的审批、队列和进度互不影响。
2. 等需要的答复到齐，**回复自己发出的原任务**，发送 `@lead /summary 按风险排序`。可以选择原参与者或其他已获授权的 Bot。汇总只采集指令前已有的回复，不会等其他 Agent 完成。
3. 需要交给另一个 Bot 时，仍回复原任务，发送 `@next /takeover 根据已有回复拟定验证计划`。说明必填。汇总和接手均走目标的默认会话和审批流程。

每次只指定一个汇总者或接手者，别名和指令间使用一个空格。它必须在原任务发出前就有本群接收权限。只传递原文前 2048 个字符，以及每个被点名 Bot 最后一条直接回复的前 1024 个字符，最多 8 个 Bot。超过数量请分组。附件和私聊记录不随任务转交。机器人发送的消息不会唤起其他机器人。

群内别名优先于本地角色。`@alpha @beta 任务` 会发给两个同名群机器人。仅调用 alpha 内部的 beta 角色时用 `@alpha /role beta 任务`。已有任务在同一 bridge 内交接用 `@alpha /handoff 123 @beta 复核`。指令参数中的别名不参与群投递。

## Agent 收件箱与多人协作

在已有 bridge 配置中加入 `"report_state":true`，在「设置 → 机器人 → Agent 收件箱」查看自己各个 Bot 的任务。打开后每 10 秒刷新。在线、忙碌、待审批和离线按机器人计数。同一群的同一条任务会合并显示进度和各自状态。点击任务定位原消息，按原会话的权限继续。旧服务端应先升级再打开上报。关闭上报后旧快照会变为离线，轮换或撤销密钥、关闭接收会清除对应快照。手机也可在 Bot 私聊发送 `/inbox`。群内请加 Bot 别名前缀，群内只列出自己在本群的任务。

```json
{
  "state": "/home/alice/.local/state/chat-bot/work.json",
  "report_state": true,
  "default": "dev",
  "roles": {"review": "qa"},
  "sessions": {
    "dev": {"program": "/opt/bin/planner", "adapter": "json"},
    "qa": {"program": "/opt/bin/reviewer", "require_approval": true}
  }
}
```

1. 发送 `@dev 检查变更`。JSON 程序从标准输入读取文本，返回 `{"text":"请确认范围","waiting":true}` 时任务进入「等我回复」。本机 HTTP 回调也支持该字段。默认按已完成处理。普通文本和 Codex 输出不会被解析成控制指令。
2. 用 `/continue 123 只看本次变更` 继续。每次产生新任务号。程序从 `CHAT_PARENT_ID` 或回调的 `parent_id` 获取上一个任务号。无状态程序需要自行按来源保存上下文。
3. 用 `/handoff 124 @review 复核发送顺序的测试` 交接。只转交新说明和本次附带的文件，目标会话重新检查授权与审批。角色是会话别名，群配置中的 `sessions` 必须使用真实会话名。只有原任务发送者可以在原会话继续或交接。群任务的审批只在所有者私聊进行。
4. 用 `/close 125` 关闭没有活动任务的话题，`/reopen 125` 重开。继续、交接和重试关联的任务一起收起或恢复。收件箱保留最多 64 条活动任务和 64 条最近结束的记录。关闭不会删除聊天记录。

### 接入本机 Claude Code 模型

已登录的 Claude Code CLI 可直接使用 `claude` 适配器。下例放入配置的 `sessions`。将路径替换为运行设备上的绝对路径。每个群机器人应运行独立的 bridge，设置自己的默认会话和群白名单。

```json
{
  "review": {
    "adapter": "claude",
    "program": "/home/alice/.local/bin/claude",
    "cwd": "/home/alice/review",
    "stream": true
  },
  "dev": {
    "adapter": "codex",
    "program": "/opt/bin/codex",
    "cwd": "/home/alice/src/chat",
    "args": ["-m", "gpt-6-luna"],
    "stream": true
  }
}
```

Claude Code 使用无工具的打印模式，后续通过 `--resume` 继续。Codex 使用只读沙箱。两种原生适配器的 `args` 只接受 `-m` 或 `--model` 加一个模型名，省略时沿用本机默认模型。首次绑定私聊默认上下文时可选填 `thread_id`。新建的上下文及群聊不会继承该值。

在运行模型的机器上启动 bridge。已有自定义 Claude Code 命令时，可用下面的会话替换示例中的 `dev`。程序路径和空工作目录需由运行用户持有，示例只允许模型返回文字。程序从标准输入取得本次指令，标准输出必须是一个 JSON 对象。执行失败或格式不正确时检查模型后再决定是否重试。

```json
{
  "program": "/home/alice/.local/bin/claude-qwen4",
  "adapter": "json",
  "cwd": "/home/alice/.local/state/chat-bot/workdir",
  "require_approval": true,
  "timeout_seconds": 120,
  "args": [
    "-p", "--setting-sources", "user", "--disable-slash-commands",
    "--strict-mcp-config", "--tools", "", "--no-session-persistence",
    "--output-format", "text", "--system-prompt",
    "仅输出一个 JSON 对象。text 为简短中文答复，waiting 为是否需要用户补充信息的布尔值。不要添加 Markdown 围栏。"
  ]
}
```

该配置不保留模型会话，继续或交接时请在说明中写全所需事实。bridge 不把 Bot 密钥传给子进程，模型自身的配置由运行用户管理。要让模型主动调用 Chat 工具，请为独立的 MCP 宿主按上文配置权限。

### 断线恢复和离线提醒

桥接常驻时只在任务可执行时启动本机程序。断线后自动重连，机器恢复后沿用原状态文件补读消息，执行中断的任务需要人工判断是否重试。首次启动默认跳过之前的消息，确认已有消息都可以处理时才显式设置起始 `offset`。服务端记录最近一次上报时间，超过 90 秒显示离线。`chat-bot watch` 只查询，`chat-bot watch --notify` 对已上报过的同一次离线向所有者私聊发一次提醒。检查器可以放在另一台在线机器，无需读取任务、启动 Agent 或共享状态文件。

Linux 可用 [用户服务模板](../../ops/systemd)。以下命令在仓库根目录执行。先把 `chat-bot` 安装到 `~/.local/bin/`，将实际配置存为 `~/.config/chat-bot/work.json`。同目录 `work.env` 每行存一个 `CHAT_BOT_URL=...` 或 `CHAT_BOT_TOKEN=...`，文件权限 0600，目录权限 0700。保持密钥文件在工作树和附件目录之外。模板不会默认启用。

```bash
install -d -m 700 ~/.config/chat-bot ~/.config/systemd/user
install -m 644 ops/systemd/chat-agent@.service ops/systemd/chat-agent-watch@.{service,timer} ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now chat-agent@work.service
# 在负责提醒的机器上按需启用，只需要对应的环境文件
systemctl --user enable --now chat-agent-watch@work.timer
```

服务进程异常退出后自动拉起。用户服务需要用户会话运行，无法远程开机。检查器和桥接都停机时不会主动发送通知。停用时在对应设备执行 `systemctl --user disable --now chat-agent@work.service` 或 `systemctl --user disable --now chat-agent-watch@work.timer`。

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
