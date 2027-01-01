# Chat 自动化接入

[Agent 接入与收件箱](rust/bot/README.md#agent-收件箱与多人协作)支持在多个客户端查看任务、定位原消息、审批和交接。给 AI 助手使用的操作指南在 [chat-agent 技能](skills/chat-agent/SKILL.md)。

如果只想在私聊里接收 AI Agent 的阶段总结，或从手机给它追加任务，请看 [chat-bot 接入指南](rust/bot/README.md)。其他语言可以直接使用 [机器人 HTTP API](rust/bot/API.md)。每个[机器人](docs/bot-management.md)使用独立密钥，默认只与创建者私聊。将机器人授权到群组或频道后，发送时通过 `X-Chat-Conversation` 指定目标。群内可直接回复机器人，也可以发送 `@alpha @beta 分别复核这个方案`。开启状态上报后，发送 `@alpha @beta @lead /auto lead 分别复核并汇总` 可自动等待答复。也可以回复自己的原消息并发送 `@lead /summary`，让[指定的 Agent 汇总](rust/bot/README.md#群内同时指派多个-agent)。

## 频道发布 API

脚本、CI 和 AI Agent 可以通过 HTTP POST 向频道发送文字、Markdown、图片或文件。消息以频道所有者的身份发布，订阅者在聊天客户端接收。C++ 和 Rust 服务端使用同一接口。

## 确认频道和发布权限

1. 在能访问服务的 Tailscale 设备上执行请求。当前内网服务地址是 `http://100.90.77.1:18080`。可先运行 `curl --noproxy '*' -fsS http://100.90.77.1:18080/health` 检查连通性，这不会发送消息。
2. 频道可以重名。按公开标识搜索，核对所有者并复制发布地址。例如 alice 的「开发资讯」是 `@channel_3`，对应 `POST /api/v1/channels/3/messages`。路径只填数字 ID。
3. 只有频道所有者能管理密钥。iOS 打开频道右上角 ⓘ →「发布 API」，Qt 或 Rust Iced 桌面端在频道列表选择自己的频道 →「发布 API」。创建并保存密钥，完整密钥只显示一次。

**自动化程序和 AI Agent 只向用户授权的目标发布。** 频道标识可以分享，发布密钥必须保密。为每个程序单独创建密钥，每频道最多 32 个。通过密钥管理器注入，避免写入仓库、命令历史、日志或聊天消息。密钥泄露时在「发布 API」撤销并更换。

## 用 Bash 和 curl 发布

以下示例使用 Bash 和 curl 7.76 或更高版本。在同一个终端执行初始化，按提示输入频道数字 ID 和发布密钥。自动化任务可预先设置 `CHAT_CHANNEL_ID` 和 `CHAT_PUBLISH_TOKEN`，跳过两个 `read` 命令。

```bash
set +x
read -rp '频道数字 ID: ' CHAT_CHANNEL_ID
read -rsp '发布密钥: ' CHAT_PUBLISH_TOKEN
printf '\n'

chat_publish() {
    local LC_ALL=C event_id=${1:-}
    if [[ ! $event_id =~ ^[[:graph:]]{1,128}$ ]]; then
        echo '请指定 1 到 128 个可见 ASCII 字符作为事件 ID' >&2
        return 2
    fi
    shift
    if [[ ! ${CHAT_CHANNEL_ID:-} =~ ^[1-9][0-9]*$ || -z ${CHAT_PUBLISH_TOKEN:-} ]]; then
        echo '请检查频道数字 ID 和发布密钥' >&2
        return 2
    fi
    printf 'Authorization: Bearer %s\n' "$CHAT_PUBLISH_TOKEN" |
        curl --disable --noproxy '*' --silent --show-error --fail-with-body \
            --connect-timeout 5 --header @- --header "Idempotency-Key: $event_id" \
            "$@" "http://100.90.77.1:18080/api/v1/channels/$CHAT_CHANNEL_ID/messages"
}
```

**下列每条命令都会实际发布消息。** 按需选择一条，把第一个参数换成自己的事件 ID。新消息用新 ID，同一条消息重试时保留原 ID。

### 纯文字

```bash
chat_publish build-824-status -H 'Content-Type: text/plain' \
    --data-raw '桌面客户端构建完成。'
```

### Markdown 和回复

把 `102` 换成本频道要回复的消息 ID。独立消息省略 `reply_to`，普通文字省略 `markdown`。程序生成动态内容时使用 JSON 序列化器处理引号和换行。

```bash
chat_publish build-824-details -H 'Content-Type: application/json' \
    --data-raw '{"text":"**测试完成**\n所有用例通过。","markdown":true,"reply_to":102}'
```

### 图片和文件

每次请求只发一个附件。替换为可读取的本地文件路径，curl 会自动生成 `multipart/form-data` 请求头和分隔符。说明和回复均可省略。

```bash
chat_publish build-824-preview -F 'image=@screenshot.png' \
    --form-string 'caption=新版界面预览'
```

```bash
chat_publish build-824-report -F 'file=@report.pdf' \
    --form-string 'caption=测试报告' --form-string 'reply_to=102'
```

使用完毕可运行 `unset CHAT_PUBLISH_TOKEN`。函数通过标准输入传递认证头，调用时请用参数或文件提供消息内容。

## 接口约定

其他语言使用 `POST /api/v1/channels/{channel_id}/messages`，请求头必须携带 `Authorization: Bearer <发布密钥>`。请求体按下表选择一种格式，不要额外传入频道、发送者或其他未列出的字段。

| Content-Type | 必填内容 | 可选字段 |
| --- | --- | --- |
| `text/plain` | UTF-8 文字原文 | 无 |
| `application/json` | `text` 字符串 | `markdown` 布尔值（默认 `false`），`reply_to` 正整数 |
| `multipart/form-data` | `image`（PNG、JPEG）或 `file`（任意文件），带文件名和二进制内容 | `caption` 文字说明，`reply_to` 十进制消息 ID |

- 文字和 JSON 的整个请求体上限为 64 KiB，最终消息还要容纳发送者和引用等信息。长内容建议作为文件发送。文字和说明不能全为空白或包含 NUL。
- 附件最大 4 GiB，文件名最长 255 个 UTF-8 字节，不能包含路径分隔符或控制字符。说明最多 1024 个 Unicode 码点。附件发布依赖服务端对象存储。
- `reply_to` 必须指向同一频道中所有者可见且未删除的消息。成功响应中的 `message_id` 可供后续回复。

## 确认结果和安全重试

成功返回 HTTP 200。检查 `ok` 为 `true`、`channel_id` 与目标一致，并记录 `message_id`。以下示例表示消息 102 已发布到频道 3。

```json
{"ok":true,"channel_id":3,"message_id":102}
```

建议自动化调用始终发送 `Idempotency-Key` 请求头。值为 1 到 128 个不含空格的可打印 ASCII 字符，可用任务编号加消息用途。每条消息在首次请求前保存该值。

- 同一发布密钥、同一事件 ID、相同内容会返回原消息 ID。服务重启或使用同一数据库切换 C++ 和 Rust 服务端后仍可去重。
- 重试时保持正文、格式、回复目标、文件名、文件内容和说明不变。更换发布密钥或省略幂等头后，服务端无法按原请求去重。
- 网络超时不代表发布失败。使用原密钥和原事件 ID 有限次退避重试。若首次请求未带幂等头，先在频道核对结果。

失败通常返回形如 `{"ok":false,"error":"invalid_publish_key"}` 的 JSON。按 HTTP 状态码处理，具体错误字符串可能因服务端实现而异。

| HTTP | 处理方式 |
| --- | --- |
| 400 | 检查字段、编码、空白内容、回复目标及幂等头。 |
| 401 | 检查密钥是否完整、已撤销或属于其他频道。 |
| 404 / 405 | 核对发布地址、数字频道 ID 和 POST 方法。 |
| 409 | 同一事件 ID 已用于不同内容。核对原消息，确认要另发一条后再分配新 ID。 |
| 413 / 415 | 缩小请求体，检查 Content-Type 和图片实际格式。其他图片格式可用 `file` 发送。 |
| 429 | 每个发布密钥在 60 秒内最多发布 60 条新消息，服务端并发繁忙也会返回此状态。降低并发，等待后重试。 |
| 408 / 5xx | 检查网络、服务端和存储状态。对暂时性故障按上述规则重试。 |

接口回归用例见 [频道发布验收测试](ops/acceptance/channel_post.py)。

## 服务端性能对比

用 Release 构建的 C++ 和 Rust 服务端运行同一批回环 WebSocket 请求。脚本给每个进程创建独立的临时数据库和测试账号，退出时删除临时数据。请在隔离的开发环境中运行，不需要连接线上数据库或对象存储。

Python 需要 `websockets>=14,<17`，SQLite 需要支持 FTS5、`contentless_delete` 和 `concat_ws`。Linux 可以加载仓库随附的 SQLite，避免 Python 和服务端的数据库能力不一致。以下命令在仓库根目录执行，SQLite 安装目录首次使用时必须不存在。

```bash
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build --target server
cargo build --locked --release --bin chat-server
ops/build-sqlite-runtime.sh build/bench-sqlite
ops/with-sqlite-runtime.sh build/bench-sqlite python3 ops/acceptance/server_perf.py \
  build/server target/release/chat-server --out build/server-perf.json
```

如果 Python 自带的 SQLite 满足要求，可直接执行 `python ops/acceptance/server_perf.py <服务端路径> ...`。Windows 下传入对应的 `.exe` 路径。可重复指定 `--case` 单独对比场景，例如 `--case history_before --case history_after`。用 `--help` 查看全部参数。

默认填充 120 个群共 40,000 条消息，另有 5,000 条私聊消息。普通请求预热 3 次、采样 20 次。分页游标从私聊的真实消息 ID 中选取，并校验返回顺序和页边界。延迟单位为毫秒，吞吐量按每秒请求数或消息数计算。并发写入和搜索单独按批次计时。重叠次数只统计客户端请求区间相交的样本，不能据此判断服务端线程是否同时执行。对比版本时建议交换二进制顺序复测，保留机器负载和构建参数。

## Windows 安装包

Windows 构建工作流继续输出原有的 `chat-windows-x64.zip`，另用 Inno Setup 6 生成 `Chat-Setup-<版本>-x64.exe`。安装包包含 Qt 和 Rust 两个桌面客户端、C++ 服务端及主题文件。默认只启动 Qt 客户端，服务端不会自动启动。版本号来自 Cargo 工作区的 `chat-desktop` 包。

本地打包时先按 `.github/workflows/build.yml` 的 Windows 步骤把 Qt 应用、运行库、插件、主题和服务端放入 `dist`，再把 Rust Release 版的 `chat-desktop.exe` 放入同一目录。运行 `ISCC.exe /DMyAppVersion=0.1.0 installer/chat.iss`，将示例版本替换为实际版本。安装程序输出到 `dist-installer`。打包前请确保 `dist` 中只有本次分发的文件。

## 群邀请与成员管理

群主或管理员在 Qt、Rust Iced 桌面端打开群资料 →「群管理」→「邀请、封禁与日志」。选择临时邀请码有效小时数和使用次数，生成后复制给受邀人。多个邀请码独立生效，可分别撤销。原有的长期邀请码继续有效，需要在群管理页另行撤销。

在成员菜单选择「封禁成员」会立即将普通成员移出群。封禁期间通过邀请码和好友邀请均无法入群。解除封禁后仍需重新加入。群主和管理员不能被封禁，只有群主能调整管理员身份。

已登录的 WebSocket 客户端可调用 JSON-RPC 方法 `group_governance`。所有操作都要传群 ID `conversation` 和 `action`，例如生成有效期一天、可用三次的邀请。

```json
{"jsonrpc":"2.0","id":1,"method":"group_governance","params":{"conversation":42,"action":"issue","seconds":86400,"max_uses":3}}
```

| action | 其他参数 | 用途 |
|---|---|---|
| `inspect` | 可选 `before` | 查询管理面板。封禁名单每页 50 人，用返回的 `next` 取下一页 |
| `issue` | `seconds` 为 1–2592000，`max_uses` 为 1–10000 | 每群最多同时保留 50 个临时邀请码，新码在 `issued` |
| `revoke` | `token` | 撤销一个临时邀请码，未审批的关联申请同时失效 |
| `ban`、`unban` | `user` | 封禁或解除封禁指定用户 ID |

返回值包含 `changed`、`issued`、可用临时邀请码 `invites`、封禁名单 `bans`、分页游标 `next` 和最近 50 条操作 `events`。日志记录操作人、动作、目标用户（0 表示无特定目标）和时间，不记录邀请码内容。时间均为 Unix 毫秒。

受邀人仍调用 `join_group` 并传入去掉分隔符的 8 位 `token`。开启审批后，提交申请不占次数，批准时再次检查有效期和余量。审批前到期、用尽或撤销的临时邀请码无法再获批。重复加入、拒绝申请均不计次。同一用户在同一群只有一份待审申请，以最近使用的有效邀请码为准。

## 群话题

在 Qt 或 Iced 的群聊附件菜单里点「发起话题」，填写标题并确认。两端都会保留正在编辑的草稿。话题以普通群消息 `# 标题` 发布，旧客户端也可以直接回复。

右键点击任意群消息，选择「查看话题」即可看到这条消息所在的讨论，包括其他分支。选择一条回复后会回到原输入框。点击「刷新」查看最新回复，或点「加载更早的回复」继续翻页。话题沿用群聊的可见范围，撤回或清除上级消息后，其下的回复从最近可见的消息开始显示。

客户端用 `get_messages` 传入 `conversation` 和 `thread`（讨论内任意一条消息的 ID）。每页最多 50 条，按 ID 升序返回。`has_more` 为真时，将本页第一条消息的 ID 作为 `before` 加载上一页。话题查询不能与搜索、分类、增量同步、未读定位或其他方向的游标混用。

## Linux 客户端与服务端切换

构建后使用统一入口 `ops/chat`。两个角色独立选择 `cpp` 或 `rust`，地址、端口、数据库、对象存储和更新目录都可以保持不变。下面示例沿用已配置的 `CHAT_S3_*` 环境。

```bash
ops/chat server cpp 18080 64 /var/lib/chat-server/chat.sqlite --bind 100.90.77.1
ops/chat desktop rust ws://100.90.77.1:18080/ws
```

切换服务端时先停止原进程，等它释放数据库再启动另一个版本。客户端会短暂断线重连。切换桌面端时先让草稿和待发消息同步完成，再关闭原窗口，换用另一个版本登录。

## Linux 桌面端更新

Qt 和 Iced 均可通过 C++ 或 Rust 服务端在 Tailscale 内下载签名更新。新版本在下次启动时试运行，启动失败会自动退回旧版。详见[构建、切换、发布与回退步骤](docs/desktop-updates.md)。

## Linux 桌面端验收

构建 Qt 客户端、Rust Iced 发布版和一个服务端后，在仓库根目录运行以下命令。需要支持用户和网络命名空间的 Linux、unshare、ip、Xvfb、xauth、dbus-run-session、xdotool、xclip、ImageMagick，以及 Python 的 websockets、boto3 和 Pillow。

```bash
python3 -B ops/acceptance/ui_suite.py --qt build/qt/client \
    --iced target/release/chat-desktop --server target/debug/chat-server
```

每个用例启动隔离的虚拟屏幕、临时数据库和回环服务。默认检查群话题、投票、消息右键菜单和 Bot 指令。可重复使用 `--case` 选择其他检查，完整列表见 `--help`。在运行 `ops/acceptance/linux.sh` 前设置 `CHAT_ICED_BIN` 为 Rust 客户端绝对路径，可将这组功能检查加入 C++ 服务端验收。

加 `--output 新目录` 可保留分步截图，加 `--pixels` 可严格比较双端截图。默认自动清理临时文件。退出码 0 表示所选检查通过，1 表示存在像素差异，2 表示功能或采集失败。时钟、光标和字体渲染差异也会计入。

常用的切换和阅读检查可按以下命令单独运行。示例沿用上面的默认程序路径。

```bash
python3 -B ops/acceptance/rust_interop.py --cpp build/server --rust target/release/chat-server
python3 -B ops/acceptance/ui_switch.py
python3 -B ops/acceptance/ui_suite.py --case sending --server build/server --restart-server target/release/chat-server
python3 -B ops/acceptance/ui_suite.py --case selection --case rich --case overlays --case offline
python3 -B ops/acceptance/ui_suite.py --case history --history-rounds 15
python3 -B ops/acceptance/ui_suite.py --case motion --case idle --case sending
```

双语言发布前运行 `bash ops/acceptance/dual.sh build target/release`。预先构建两款桌面程序、两款服务端、`chat-bot` 和 `chat-update`。脚本在临时数据库上执行两种顺序的服务端切换，验证 Agent 权限、离线与任务恢复、Bot API、两款桌面的指令补全、断线重发、签名更新和回退。设置 `SILO_BIN` 后也检查对象存储。

- `rust_interop.py` 使用同一地址、端口和数据库双向切换服务端，检查更新下载、会话恢复、消息去重、频道、群邀请和 Bot。给 `ui_suite.py --case sending` 加上 `--restart-server` 可以在丢失回执后换用另一个服务端，交换两个路径即可验证反向切换。
- `ui_switch.py` 在同一临时用户目录按 Qt → Iced → Qt 的顺序启动客户端。它会验证账号和地址、主题、最近表情、发送键，以及两个账号的服务端草稿隔离。每次登录独立完成。
- `history` 在群聊里预置 3,000 条记录。首轮上翻后反向滚动返回底部，后续轮次点击未读按钮。每轮检查收到新消息时的阅读位置和未读数。输出的 `mapped_ms` 从启动进程计到检测到窗口，`rss_kib` 和 `final_rss_kib` 为轮次前后的常驻内存，`scroll_cpu_ms` 是上翻期间的进程 CPU 时间。`scroll_ms` 包含滚轮事件注入和等待画面稳定的时间，不能用它推算帧率。
- `motion` 需要 python-xlib。它在上翻期间反复采样消息区的一条窄带，输出采样次数 `samples`、内容变化次数 `changes` 和相邻变化的中位间隔 `median_gap_ms`。窄带可能漏掉局部更新，不能据此计算屏幕帧率。建议在相同机器和输入条件下重复运行，结合 CPU 时间和实际翻页数比较。
- `idle` 记录一分钟静置期间的进程 CPU 时间和常驻内存，随后暂停测试客户端，向群聊发送三条消息，恢复后核对画面和未读数。这个用例只暂停隔离的测试进程，系统休眠仍需单独验证。
- `sending` 还会在服务端已写入消息时扣住回执，断开连接并重启临时服务。接收端核对消息 ID、条数和顺序，包括用户主动发送的两条相同正文。
- `--case desktop` 另需 Python 的 dbus-next 和 python-xlib。`--case preview` 和 `--case picture-send` 需要可执行的 `silo`，也可通过 `SILO_BIN` 指定路径。测试自行启动临时对象存储。

比较滚动开销时，请同时查看分页请求数 `pages` 和可见记录。两端均由 xdotool 上翻 128 次。在本次 Xvfb 环境里，模拟滚轮按下和释放分别触发了 Iced 的滚动，Qt 只在释放时移动。同样的点击次数可能滚过不同距离。用 `--output` 保存截图，可从 `history-0-older.png` 核对实际位置。

五种主题的登录、主界面、群聊、频道和侧栏菜单另用以下命令对照。输出目录必须尚不存在，结果包含原图、并排图和分区域统计。

```bash
python3 -B ops/acceptance/ui_themes.py /tmp/chat-themes \
    --qt build/qt/client --iced target/release/chat-desktop --server target/debug/chat-server
```
