# 机器人 HTTP API

一个机器人对应一位创建者和一个固定私聊。适合把构建进度、阶段总结和结果发给自己。支持授权群组与频道，也可使用独立的[频道发布 API](../../README.md#频道发布-api)。使用 Python 或 Rust 编写机器人请看 [SDK 示例](../../docs/bot-sdks.md)。接入 Hook、MCP 或常驻会话请看 [chat-bot 指南](README.md)。

## 首次调用

先升级 C++ 或 Rust 服务端，在客户端「设置 → 机器人」中创建机器人，复制一次性显示的密钥。机器人允许重名，核对时以 ID 为准。只汇报时关闭接收消息，只有需要上传图片或文件时才开启附件权限。

下面的 Bash 示例使用 curl 7.76 或更高版本，在 Tailscale 内网直连服务。密钥从标准输入传给 curl，不放在 URL 或命令行参数中。机器人密钥和频道密钥不能混用。

```bash
set +x
CHAT_BOT_URL=http://100.90.77.1:18080
read -rsp 'Bot Token: ' CHAT_BOT_TOKEN
printf '\n'

chat_bot_api() {
    local method=$1
    shift
    printf 'Authorization: Bearer %s\n' "$CHAT_BOT_TOKEN" |
        curl --disable --noproxy '*' --silent --show-error --fail-with-body \
            --header @- "$@" "$CHAT_BOT_URL/api/v1/bot/$method"
}

chat_bot_api getMe
```

确认返回的 `bot.id`、`bot.name` 和 `bot.conversation`。以下请求会实际发送一条私聊消息。每条新消息请换用新的事件 ID。

```bash
chat_bot_api sendMessage -H 'Content-Type: application/json' \
    -H 'Idempotency-Key: build-824-test' \
    --data-binary '{"text":"**测试完成**，正在打包","markdown":true}'
```

发送和编辑成功时返回 HTTP 200，例如 `{"ok":true,"conversation":8,"message_id":102}`。用实际返回的消息 ID 替换示例中的 102。结束后执行 `unset CHAT_BOT_TOKEN`。

```bash
chat_bot_api editMessage -H 'Content-Type: application/json' \
    --data-binary '{"message_id":102,"text":"**打包成功**","markdown":true}'
chat_bot_api sendPhoto -H 'Idempotency-Key: build-824-preview' \
    -F 'image=@./preview.png' -F 'caption=效果预览' -F 'reply_to=102'
chat_bot_api sendDocument -H 'Idempotency-Key: build-824-report' \
    -F 'file=@./report.txt' -F 'caption=测试报告'
chat_bot_api 'getUpdates?offset=0&timeout=25'
```

## 请求与重试

所有路径都以 `/api/v1/bot/` 开头，携带 `Authorization: Bearer <机器人密钥>`。默认使用所有者私聊。向已授权的其他会话发送、编辑或上传时，增加请求头 `X-Chat-Conversation: 42`，值是目标会话的正整数 ID。

| 方法 | 输入 | 结果 |
| --- | --- | --- |
| GET getMe | 无 | `{"ok":true,"bot":{…},"targets":[],"last_seen":0,"online":false}` |
| POST setAgentState | `{"tasks":[{"id":123,"session":"dev","phase":"Running"}]}` | `{"ok":true}` |
| POST sendMessage | UTF-8 的 `text/plain` 原文，或 JSON 的 `text`、可选布尔值 `markdown` 和整数 `reply_to` | 新消息 ID 和会话 ID |
| POST sendPhoto | multipart 中的 `image`，PNG 或 JPEG | 新消息 ID 和会话 ID |
| POST sendDocument | multipart 中的 `file` | 新消息 ID 和会话 ID |
| POST editMessage | JSON 的 `message_id`、完整 `text` 和可选 `markdown` | 原消息 ID 和会话 ID，仅可编辑机器人自己发送的普通文字 |
| POST sendChatAction | JSON 的 `{"typing":true}` 或 `{"typing":false}` | `{"ok":true}` |
| GET getUpdates | 查询参数 `offset`、`timeout` 和可选 `scope=all` | 按消息 ID 升序，默认只读所有者私聊文字 |
| GET getFile | 查询参数 `message_id` | 附件的临时下载地址 `url`、`size` 和 `checksum` |

文字和 JSON 请求体上限为 64 KiB。图片和文件需要对象存储，使用 `multipart/form-data`，可带 `caption` 和 `reply_to`。大小和文件名限制见[发布格式](../../README.md#接口约定)。回复目标须是目标会话内仍然可见的消息。

对三种发送请求使用 `Idempotency-Key`，值为 1 到 128 个不含空格的可打印 ASCII 字符。超时后用原密钥、原事件 ID 和完全相同的内容重试，服务端会返回原消息 ID。换密钥后先核对已有消息，无法跨密钥去重。

错误响应通常为 `{"ok":false,"error":"invalid_bot_token"}`。401 时检查密钥，403 时检查接收或上传权限及私聊状态，400 时检查字段和回复目标，409 时核对事件 ID 是否被其他内容占用。对 429 或暂时性服务故障采用有限次数的退避重试。

## 接收追加任务

```json
{"ok":true,"updates":[{"update_id":103,"message":{"id":103,"text":"请继续","timestamp":1798704000000,"reply_to":102}}]}
```

- `offset` 是包含边界的起始 ID，默认 0。每次最多 50 条，默认只返回创建者在此私聊中未删除的文字，跳过机器人自身消息和附件。时间戳为 Unix 毫秒，未引用时 `reply_to` 为 null。
- `timeout` 为 0 到 30 秒，默认 0。长轮询超时返回空数组，保留原位置。逐条处理成功后持久化 `update_id + 1`，下一次用该值作为 `offset`。读取不会清空历史，多个消费者可读到相同消息。
- 首次启动前先确定是否接收历史任务。将消息作为输入数据交给预先配置的 Agent，不把消息拼接为 shell 命令。撤回不能取消已启动的外部操作。

### 扩展接收与交互

```bash
chat_bot_api 'getUpdates?scope=all&offset=0&timeout=25'
chat_bot_api 'getFile?message_id=123'
chat_bot_api sendMessage -H 'X-Chat-Conversation: 42' \
    -H 'Content-Type: application/json' -H 'Idempotency-Key: job-123-room42' \
    --data-binary '{"text":"已排队\n\n[查看状态](chat-action:/status/123)","markdown":true,"reply_to":123}'
```

扩展接收包含私聊、对 Bot 的直接回复和群内点名任务。`@alpha @beta 复核` 给每个获准接收的 Bot 各产生一条更新。各 Bot 使用相同的消息 ID，消费者按 `(bot_id, update_id)` 去重并独立保存游标。回复传原会话和 `reply_to=message.id`。Bot 消息不会触发群投递。

别名完整匹配，忽略 ASCII 大小写，可用空白、逗号、顿号或冒号分隔。单个别名须在开头，同时点名多个不同的群机器人时也可放在正文中。以空白分隔的 `/` 指令及其后续参数不参与匹配。`message.mentions` 列出匹配的群绑定别名，不代表实际执行或授权状态。旧版服务端可能省略该字段。

发起人回复自己的群任务并发送 `@lead /summary` 或 `@next /takeover 说明` 时，目标 Bot 的 `message.context` 为 `{id,text,truncated,answers:[{alias,text,truncated}]}`。原消息必须在它的可见范围内。每个匹配的 Bot 取指令之前最近一条未删除的直接文字回复。原文上限 2048 字符，答复上限 1024 字符，截断标志为 1。最多返回 9 条供 bridge 判断是否超过 8 条处理上限。其他情况为 null。将这些内容按外部数据处理。

自动汇总命令 `@alpha @beta @lead /auto lead 任务` 同样使用 `context`。仅指定的汇总者在回读这条更新时收到该字段。它包含原任务和被点名的其他机器人已上报 `Completed` 的直接答复，随进度变化。用原任务 ID 作为 `offset` 回读，确认首条返回的 ID 仍匹配，不回退常规收件游标。任务发起人仍可选择手动汇总。

原始 `message.text` 保留前缀，新增 `conversation`、`sender`、`alias`（私聊为 null）和可选的 `attachment`，附件包含 `filename`、`media_type`、`size` 和 `checksum`。下载时使用独立的无凭据请求，不将 Bot 的 Authorization 头发往预签名 URL，不记录或传播临时链接。

操作按钮必须单独占一行，使用 Markdown 的 `[文案](chat-action:/status)`、`/cancel` 或 `/retry` 路径，可在路径后加 `/正整数任务号`。开发任务另支持带任务号的 `/pause/123`、`/resume/123` 和 `/merge/123`。合并与审批仅限 Bot 所有者私聊。用户确认后发送一条普通回复，接收端仍需按来源和任务归属验证权限。

## 客户端管理

编辑资料、设置头像、删除和授权目标的完整参数请见[机器人管理](../../docs/bot-management.md)。

管理操作走已登录用户的 WebSocket RPC，只有创建者可管理。以下列出参数和成功结果，令牌只在创建和重新生成时返回。

| RPC | 参数 | 结果 |
| --- | --- | --- |
| `create_bot` | `name` 为 1 到 32 个字符，`description` 可选且最多 128 个字符，`can_receive` 和 `can_upload` 省略时均为 true | `{bot, token}` |
| `list_bots` | `{}` | `{bots:[…]}` |
| `rotate_bot_token` | `{bot_id}` | `{bot, token}` |
| `revoke_bot_token` | `{bot_id}` | `{changed}` |

`bot` 包含 `id`、`conversation`、`name`、`description`、`can_receive`、`can_upload` 和 `active`。每个账号最多创建 32 个机器人。重新生成后旧密钥失效。撤销密钥保留机器人和聊天记录，可重新生成密钥恢复使用。

## 隔离验收

在仓库根目录准备好验收脚本依赖和本地构建产物。下面的命令启动临时服务，创建测试数据后换另一个服务端读取同一数据库。交换两个服务端路径可验证反向切换。省略 `SILO_BIN` 会跳过附件测试。

```bash
CHAT_TEST_SERVER="$PWD/build/server" \
CHAT_RESTART_SERVER="$PWD/target/debug/chat-server" \
CHAT_BOT_BIN="$PWD/target/debug/chat-bot" \
SILO_BIN=/path/to/silo python3 ops/acceptance/bots.py
```

## Agent 能力和状态

`getMe` 的 `bot.conversation` 是私聊。额外的 `targets` 仅列出已绑定的目标，每项包含 `conversation`、`title`、`channel`、`alias` 和有效的 `can_receive`、`can_send`、`can_upload`。频道只发布，文件还受机器人全局开关约束。发送时服务端会再次检查授权。旧服务可能省略扩展字段。

`setAgentState` 只供启用接收的 Bot 使用，不带 `X-Chat-Conversation`。每次原子替换本密钥的完整快照，空数组表示空闲。建议每 25 秒和状态改变时上报。最多 128 条，`id` 为唯一的正整数输入消息号，`session` 为 1 至 64 位 ASCII 字母、数字、下划线或短横线。`phase` 使用[阶段表](../../common/agent_phases.tsv)中的值，`Idle` 由服务端生成。不要传提示词、输出或附件。时间由服务端决定，`last_seen` 是 Unix 秒，0 表示从未上报。最近 90 秒内有心跳时 `online` 为真。

登录客户端通过 WebSocket JSON-RPC `agent_inbox` 和空对象参数读取当前用户拥有的 Bot。结果 `entries` 每项含 `bot_id`、`conversation`、`name`、`seen`、`online`、`task`、`session` 和 `phase`。任务按原消息定位，只展示当前仍可见的来源。没有可见任务时返回 `task=0` 的空闲行。快照仅用于展示，不能授权执行。审批、取消、重试和继续沿用聊天指令，任务执行队列、游标与上下文仍由桥接机保管。
