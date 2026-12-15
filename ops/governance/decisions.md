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

补充（第 5 轮）：群简介字符上限 `kMaxGroupDescriptionLength` 与公告校验 `valid_group_notice` 同样归入 `chat/text.hpp`。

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

## ADR-004 共享基础设施独立为 common 组件，依赖方向由 lint 检查

状态：已采纳

背景：WebSocket 握手、SQLite 封装、阻塞工作线程、curl 传输与诊断日志由服务端、SDK、Qt 共用，但放在服务端的 `src/` 中。SDK 与 Qt 因此把整个 `src/` 加入包含路径，能看到全部服务端内部头文件；这几份源文件还在服务端和 SDK 中各编译一次。另外 `s3_settings` 定义在上层的 `s3_objects.hpp`，使 `s3_signer` 与 `s3_objects` 互相包含。

决策：
- 这 6 个模块移入 `common/`，构建为静态库 `chat_common`，服务端、SDK、Qt 链接它；SDK 与 Qt 的包含路径不再含 `src/`。
- `s3_settings` 下移到 `s3_signer.hpp`，`s3_signer.cpp` 不再包含 `s3_objects.hpp`。
- `ops/lint.py` 检查依赖方向：`common/` 只依赖自身且不使用 `chat/` 公共头；SDK 只依赖 `client/` 与 `common/`；Qt 只依赖 `qt/src`、`common/` 与 `chat/` 公共头；服务端只依赖 `src/`、`common/` 与 `chat/` 公共头。
- 全仓库头文件包含图保持无环，由 `ops/lint.py` 检查。

## ADR-005 JSON-RPC 通知信封的唯一构造点

状态：已采纳

背景：服务端推送通知时，19 处手工拼接 `{"jsonrpc":"2.0","method":...}`，3 处各自声明 `{jsonrpc, method, params}` 结构体交给 `json_codec`。拼接写法绕过了转义，`conversation` 事件的同一段字符串重复 7 次。

决策：
- `src/json_rpc.hpp` 提供 `json_rpc_notification(method, params)`，信封在此处写出，参数由 `json_codec` 序列化；空参数使用 `json_rpc_no_params`。
- 会话变更与移除事件在 `src/server_events.hpp` 中定义，`chat_session::publish_conversation_changed` 负责序列化与广播。
- 其余事件的参数在使用处以聚合体声明，字段名与类型与 SDK 解析的结构一致，事件形状不变。
- `ops/lint.py` 禁止在 `src/json_rpc.hpp`/`.cpp` 以外出现 JSON-RPC 版本字面量。

## ADR-006 接口层响应体统一序列化

状态：已采纳

背景：约 20 处响应以字符串字面量或拼接写出，如 `{"changed":true}` 存在两种写法。

决策：单字段响应使用 `serialize_json_rpc_field(key, value)`，多字段响应使用聚合体与 `serialize_json_rpc_value`，嵌入已序列化的消息使用 `json_rpc_raw`。`ops/lint.py` 禁止接口层出现 JSON 对象字面量。

## ADR-007 语言标准使用 C++23

状态：已采纳（用户确认）

背景：C++26 只为静态反射引入，反射已改用 Boost.PFR。C++26 迫使最低 CMake 为 3.30，本机只有 3.28。全部第一方、第三方编译单元与验收探针在 `-std=c++23` 下通过，CMake 3.28 能完成配置与完整构建。

决策：`CMAKE_CXX_STANDARD` 改为 23，`cmake_minimum_required` 改为 3.28，README 同步。将来需要 C++26 特性时再整体升级。
