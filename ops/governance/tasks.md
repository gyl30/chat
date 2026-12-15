# 治理任务池

## 已完成

- T1 JSON-RPC 错误码唯一来源（ADR-001）
- T2 用户输入规则唯一来源（ADR-002），C3 已并入
- T3 接口层与存储层分离（ADR-003）
- T4 共享基础设施独立为 common，依赖方向 lint（ADR-004），C2、C4 已并入
- T5 群简介与公告规则补齐（ADR-002 补充）
- T6 JSON-RPC 通知信封唯一构造点（ADR-005）
- T7 接口层响应体统一序列化（ADR-006）
- T8 语言标准改为 C++23（ADR-007）
- T9 服务器错误响应唯一构造点

## 待确认（涉及协议契约或产品决策）

- Q1 `-32008` 同时表示上传不可用与设备认证缺失（`kDeviceAuthenticationRequired` 别名）。SDK 在取消查询时把 `-32008` 当作“任务已不存在”，拆分会改变旧客户端行为。
- Q2 `-32010` 同时表示头像不可用与管理员数量上限（`kAdministratorLimit` 别名）。
- Q3 `get_forwarded_messages` 在消息不可用时返回 `-32006 Message unavailable`，其他消息类接口返回 `-32007`。统一需要确认旧客户端是否依赖该值。

## 候选

- C1 `chat_widget` 与 `profile_dialog`、`profile_media`、`sidebar_search` 互相依赖：子面板读取主窗口的连接可用性、成员在线状态、历史下限与头像更新状态，并订阅其信号。拆除需要先从 `chat_widget` 提取会话状态对象，属于主窗口的较大重构，待单独评估。

## 已评估不改

- `theme_manager` ↔ `chat_background`、`client_bridge` ↔ `download_tasks`、`message_delegate` ↔ `message_list_view`：只在实现文件层互相包含，头文件无环，分别是值类型与绘制、宿主与订阅者、视图与其委托的正常协作；拆开需要引入额外接口，收益低于成本。头文件无环由 lint 保证。
