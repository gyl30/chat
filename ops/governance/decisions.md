# 架构决策记录

## ADR-001 JSON-RPC 错误码的唯一来源

状态：已采纳

背景：错误码是服务端与 SDK、Qt 客户端之间的协议契约。治理前服务端用数十处 `-320xx` 字面量，SDK 在 `error.hpp`、`login_session.hpp` 各自定义了一部分常量，Qt 和 SDK 中还有字面量比较。同一数值的含义只能靠搜索推断。

决策：全部错误码定义在 `client/include/chat/rpc_error.hpp` 的 `chat::rpc_error` 枚举中，包括 JSON-RPC 标准码。服务端 `serialize_json_rpc_error` 只接受该枚举；客户端用 `chat::error::is(rpc_error)` 判断。`ops/lint.py` 拒绝在其他第一方 C++ 文件中出现 `-320xx`、`-326xx`、`-32700` 字面量。

线上数值保持不变。已有的一值多义用同值别名显式标出，是否拆分记入待确认事项。
