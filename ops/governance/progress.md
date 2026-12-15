# 治理进度

基线：`0b195d0`，分支 `governance`，隔离 worktree。

| 轮次 | 主题 | 结果 | 验证 |
|---|---|---|---|
| 1 | 错误码唯一来源 | 新增 `chat::rpc_error`，迁移服务端、SDK、Qt 与探针全部调用方，删除 `error.hpp`、`login_session.hpp` 中的零散常量，加入 lint 约束 | 完整验收 PASS=130 |
| 2 | 输入规则唯一来源 | 共享判断函数与常量迁入 `chat/text.hpp`、`chat/message.hpp`，服务端与 Qt 全部调用方迁移，删除 `password_hash.hpp` 中的旧实现与服务端两处重复的码点计数，非法分组名改为参数错误，加入 lint 与属性测试 | 完整验收 PASS=131 |
