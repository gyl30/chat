# 治理任务池

## 已完成

- T1 JSON-RPC 错误码唯一来源（ADR-001）
- T2 用户输入规则唯一来源（ADR-002），C3 已并入
- T3 接口层与存储层分离（ADR-003）

## 待确认（涉及协议契约或产品决策）

- Q1 `-32008` 同时表示上传不可用与设备认证缺失（`kDeviceAuthenticationRequired` 别名）。SDK 在取消查询时把 `-32008` 当作“任务已不存在”，拆分会改变旧客户端行为。
- Q2 `-32010` 同时表示头像不可用与管理员数量上限（`kAdministratorLimit` 别名）。
- Q3 `get_forwarded_messages` 在消息不可用时返回 `-32006 Message unavailable`，其他消息类接口返回 `-32007`。统一需要确认旧客户端是否依赖该值。

## 候选

- C1 Qt 实现文件之间的循环包含：`chat_widget` ↔ `profile_dialog`/`profile_media`/`sidebar_search`，`client_bridge` ↔ `download_tasks`，`message_delegate` ↔ `message_list_view`，`theme_manager` ↔ `chat_background`
- C2 服务端 `s3_objects` ↔ `s3_signer` 循环包含
- C4 依赖方向的机器检查：SDK 不依赖服务端与 Qt，服务端不依赖 Qt，Qt 只通过 `chat/` 公共头使用 SDK
