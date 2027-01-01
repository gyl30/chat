# 机器人管理

在 Qt 或 Rust 桌面客户端打开「设置 → 机器人」。选择已有机器人即可修改资料、更换或清除头像、重新生成密钥、撤销密钥或删除。要创建另一个机器人，先点「新建」。生成的密钥只显示一次，复制后交给需要接入的 Agent。日常收发请使用[机器人 HTTP API](../rust/bot/API.md)。

## 把机器人加入群组或频道

1. 选择机器人，打开「群组与频道」。列表包含自己担任群主或管理员的群，以及自己创建并仍拥有的频道。重名时按会话编号区分。
2. 选择目标，填写 1 至 32 位的别名。可用 ASCII 字母、数字和下划线，保存时不带 `@`。同一会话中的机器人别名不区分大小写，不能重复。
3. 勾选需要的权限并保存。机器人全局设置限制所有授权，具体会话只能进一步限制权限。发送附件需要同时允许发送消息和上传附件。
4. 群里发送 `@Build_1 请总结本周进度`，或直接回复机器人的消息。通过桌面端的 @ 菜单选择机器人会把别名插入正文开头。同时指派时把别名放在一起，例如 `@Build_1 @Test_2 检查这次发布`。同一个别名重复出现只投递一次。群内也会投递正文中同时点名多个机器人的消息，单独在句中提及一个机器人不会触发任务。频道仅支持以频道主身份发布，机器人不能读取频道消息，也不会加入订阅者列表。

撤销群授权或移除机器人成员都会解除绑定。机器人所有者离群或失去管理权时也会自动解除。重新授权或变更别名后只接收此后发送的新消息。恢复群接收权限同样不会补收暂停期间的消息。机器人不能通过普通邀请加入群聊，也不能担任管理员或继任群主。

撤销密钥会停止 HTTP 访问，资料和授权保留，可重新生成密钥恢复使用。删除机器人会使密钥和全部授权立即失效，保留历史消息并释放一个名额。每个账号最多同时拥有 32 个机器人，同名重建会获得新的身份。

## WebSocket JSON-RPC

管理操作通过所有者已登录的 WebSocket 会话调用。数字 ID 使用正整数。机器人密钥只能调用 HTTP API，不能用于登录或管理机器人。

| 方法 | 参数 | 结果 |
| --- | --- | --- |
| `list_bots` | `{}` | `{bots:[…]}` |
| `create_bot` | `name` 必填，`description` 默认空，`can_receive` 和 `can_upload` 默认 true | `{bot,token}` |
| `update_bot` | `bot_id,name,description,can_receive,can_upload` 均必填 | `{changed}` |
| `rotate_bot_token` | `bot_id` | `{bot,token}` |
| `revoke_bot_token`、`delete_bot` | `bot_id` | `{changed}` |
| `list_bot_bindings` | `bot_id` | `{targets:[…],bindings:[…]}` |
| `set_bot_binding` | `bot_id,conversation,alias,can_receive,can_send,can_upload` 均必填 | `{changed}` |
| `remove_bot_binding` | `bot_id,conversation` | `{changed}` |

名称去除首尾空白后为 1 至 32 个字符，简介最多 128 个字符。机器人对象包含 `id,conversation,name,description,can_receive,can_upload,active`，其中 `conversation` 是与所有者的私聊编号，`active` 表示密钥是否有效。

先调用 `list_bot_bindings`，从 `targets` 中选择 `conversation`。每项还包含 `title` 和布尔字段 `channel`。已授权的 `bindings` 返回会话编号、别名、三项权限和消息可见下界 `visible_after`。仅大于该编号的群消息有机会投递。以下请求授予机器人 12 在群 34 接收指令和发送文本的权限。

```json
{"jsonrpc":"2.0","id":1,"method":"set_bot_binding","params":{"bot_id":12,"conversation":34,"alias":"Build_1","can_receive":true,"can_send":true,"can_upload":false}}
```

服务端在每次写入时重新校验权限。频道的 `can_receive` 始终保存为 false。参数无效返回 `-32602`。权限不足、名额已满或别名已占用返回 `-32009`。群内调用 `get_members` 时，机器人的 `username` 为 `bot@Build_1`，发送指令使用 `@Build_1`。持久化身份请使用成员数字 ID，别名会随会话和授权设置变化。

## 头像

沿用头像分片协议。选择静态 256 × 256 PNG，最大 1 MiB。调用 `begin_avatar_upload`，传入 `bot_id` 和原始字节数 `size`。使用返回的 `upload` 调用 `upload_avatar_chunk`，每块最多 32 KiB 原始数据，`offset` 从 0 开始按原始字节数递增，`data` 用标准 Base64 编码。最后调用 `finish_avatar_upload`，失败时可用 `cancel_avatar_upload` 取消。清除头像调用 `clear_avatar` 并传 `bot_id`。不得同时传 `conversation` 和 `bot_id`。完成上传时会再次校验机器人归属及存活状态。
