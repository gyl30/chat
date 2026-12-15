# 架构决策记录

## ADR-001 JSON-RPC 错误码的唯一来源

状态：已采纳

背景：错误码是服务端与 SDK、Qt 客户端之间的协议契约。治理前服务端用数十处 `-320xx` 字面量，SDK 在 `error.hpp`、`login_session.hpp` 各自定义了一部分常量，Qt 和 SDK 中还有字面量比较。同一数值的含义只能靠搜索推断。

决策：全部错误码定义在 `client/include/chat/rpc_error.hpp` 的 `chat::rpc_error` 枚举中，包括 JSON-RPC 标准码。服务端 `serialize_json_rpc_error` 只接受该枚举；客户端用 `chat::error::is(rpc_error)` 判断。`ops/lint.py` 拒绝在其他第一方 C++ 文件中出现 `-320xx`、`-326xx`、`-32700` 字面量。

线上数值保持不变。已有的一值多义用同值别名显式标出，是否拆分记入待确认事项。

## ADR-002 用户输入规则的唯一来源

状态：已采纳

背景：密码字节上限、投票问题与选项长度、分组名与好友备注长度、保留分组名、群公告字节上限在服务端与 Qt 各写一份数值。分组名的长度和保留名只靠数据库 CHECK 拦截，违规输入得到误导性的 `-32006 Folder or conversation unavailable`。

决策：规则以判断函数和常量的形式放在 `chat/text.hpp`（`valid_password`、`valid_label`、`valid_group_name`、`valid_short_text`、`code_point_count`、`kMaxGroupNoticeBytes`、保留名）和 `chat/message.hpp`（投票数量与长度上限）。服务端用它们做权威校验，Qt 用同一份函数做提前提示，提示文字中的数值也取自常量。`schema.cpp` 中的 CHECK 作为数据库层兜底保留。`ops/lint.py` 拒绝在其他第一方 C++ 文件中出现保留分组名字面量。

行为变化：非法分组名与好友分组名统一返回 `-32602 Invalid params`。

## ADR-003 接口层与存储层分离

状态：已采纳

背景：服务端同时存在两种写法。多数业务把 SQL 放在 `*_store`，接口处理函数只做参数校验、调用存储和推送事件；但仍有 10 个 `*_request.cpp` 与 `chat_session.cpp` 直接写 SQL，`bundle_store.cpp` 反过来实现了 `chat_session::handle_bundle`。「执行写语句并返回是否改动行、约束冲突视为未改动」的帮助函数有三份拷贝。

决策：
- 接口层（`src/*_request.cpp`、`src/chat_session*.cpp`）不调用 `prepare`/`exec`，不写 SQL 字面量。
- 存储层（`src/*_store.{hpp,cpp}`）不包含 `chat_session.hpp` 与 `json_rpc.hpp`。
- 新增 `poll_store.cpp`、`conversation_folder_store`、`member_preference_store`（置顶、通知、未读标记、隐藏、清空、批量已读）与 `bundle_request.cpp`；其余查询并入已有的 `friendship_store`、`user_store`、`message_store`、`group_access_store`、`conversation_store`、`upload_store`。
- 投票的操作由方法名字符串改为 `poll_operation` 枚举，由接口层映射。
- `exec_changed` 与 `exec_changed_unless_conflict` 在 `sqlite_database.hpp` 中定义一次。
- 以上两条约束由 `ops/lint.py` 检查。

不做：`message_history.cpp`、`attachment_cleanup.cpp` 等本身就是存储职责、但不叫 `*_store` 的文件不改名，避免无意义的移动。
