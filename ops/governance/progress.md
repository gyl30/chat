# 治理进度

基线：`0b195d0`，分支 `governance`，隔离 worktree。

| 轮次 | 主题 | 结果 | 验证 |
|---|---|---|---|
| 1 | 错误码唯一来源 | 新增 `chat::rpc_error`，迁移服务端、SDK、Qt 与探针全部调用方，删除 `error.hpp`、`login_session.hpp` 中的零散常量，加入 lint 约束 | 完整验收 PASS=130 |
| 2 | 输入规则唯一来源 | 共享判断函数与常量迁入 `chat/text.hpp`、`chat/message.hpp`，服务端与 Qt 全部调用方迁移，删除 `password_hash.hpp` 中的旧实现与服务端两处重复的码点计数，非法分组名改为参数错误，加入 lint 与属性测试 | 完整验收 PASS=131 |
| 3 | 接口层与存储层分离 | 10 个接口文件与会话中的 SQL 移入存储层，合并转发接口移出 `bundle_store.cpp`，三份「执行并返回改动」帮助函数合并到 `sqlite_database.hpp`，加入分层 lint | 完整验收 PASS=131 |
| 4 | 共享基础设施与依赖方向 | 6 个共享模块移入 `common/` 静态库，SDK 与 Qt 不再能包含服务端头文件，拆除 `s3_signer`↔`s3_objects` 循环，加入依赖方向 lint；头文件无环 lint，C1 评估入任务池 | 完整验收 PASS=131 |
| 5 | 群简介与公告规则补齐 | 群简介 256 个字符上限与公告校验并入 `chat::valid_group_notice`，服务端模板参数与 Qt 提示改用共享常量，加入属性测试 | 完整验收 PASS=132 |
| 6 | 通知信封唯一构造点 | 19 处手工拼接与 3 处自定义信封改用 `json_rpc_notification`，会话事件集中到 `server_events.hpp` 与 `publish_conversation_changed`，加入 lint | 完整验收 PASS=132（首轮 profile_media 偶发超时，单独 3/3 通过后重跑全绿） |
| 7 | 响应体统一序列化 | 20 处手写 `{"changed":…}` 等响应改用 `serialize_json_rpc_field`/`serialize_json_rpc_value`，嵌入已序列化消息用 `json_rpc_raw`，lint 禁止接口层手写 JSON 对象 | 完整验收 PASS=132 |
| 8 | 语言标准降为 C++23 | 反射移除后不再依赖 C++26；第一方、第三方与探针在 C++23 下全部通过，最低 CMake 降为 3.28 | 完整验收 PASS=132 |
| 9 | 服务器错误响应唯一构造点 | 8 处手写 `kServerError, "Server error"` 改用 `serialize_json_rpc_server_error`，群操作拒绝映射去掉兜底赋值，lint 禁止接口层出现该字面量 | 完整验收 PASS=132 |

## 收敛小结

第 1–9 轮均完成闭环：调用方全部迁移，旧实现删除，完整验收通过，并由 `ops/lint.py` 或属性测试防止回退。新增的机器约束：

- JSON-RPC 错误码只在 `chat/rpc_error.hpp` 定义；保留分组名只在 `chat/text.hpp` 定义
- 接口层不访问 SQLite、不手写 JSON 对象、不手写服务器错误；存储层不依赖会话与 JSON-RPC 层
- JSON-RPC 信封只在 `src/json_rpc.hpp`/`.cpp` 构造
- 组件依赖方向（common / SDK / Qt / 服务端）与全仓库头文件无环
- 属性测试覆盖分组名、群简介与公告的边界

剩余事项均需要决策，记录在 `tasks.md`：Q1–Q3 涉及线上错误码契约；C1 需要从 `chat_widget` 提取会话状态，属于主窗口的较大重构。
