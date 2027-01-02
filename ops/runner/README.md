# 在 Chat 群里开发、验收和交付代码

在开发机上运行一个专用的 `chat-bot bridge`。群成员提交需求，开发机返回进度、源码包和可选的截图。Bot 所有者核对后在私聊确认，Runner 只快进本机配置的分支，不会推送或部署。

## 先跑离线样例

Linux 需要 Python 3.10+、Git、bubblewrap、util-linux 的 prlimit 和可用的非特权用户命名空间。构建机使用合并的 /usr 目录布局。请在 Chat 仓库根目录运行。

```sh
python3 -B -m unittest discover -s ops/runner
```

要连同聊天和附件一起验收，请准备项目验收环境里的 websockets、boto3 和 Silo。用实际的 Silo 可执行文件路径设置 SILO_BIN。以下命令只创建临时仓库、本地数据库、测试用户和对象存储。模型由本地程序模拟，两个开发者中的一个故意提交错误输出。

```sh
cargo build --locked -p chat-bot -p chat-server
export CHAT_BOT_BIN="$PWD/target/debug/chat-bot"
export CHAT_TEST_SERVER="$PWD/target/debug/chat-server"
python3 -B ops/acceptance/runner.py
python3 -B ops/acceptance/runner.py --pause
```

用 C++ 服务端验收时把 CHAT_TEST_SERVER 换为 CMake 构建的 server。第二条命令会暂停正在构建的任务，重启 bridge 后恢复，下载并校验附件，再用临时所有者确认合并。

## 配置一个真实项目

1. 为 Runner 准备专用 Linux 用户、干净的 Git 仓库和独立的工作目录。配置 Git 提交身份，检出要接收交付的本地分支。仓库至少有一个提交。请勿在 Runner 工作时切换该仓库的分支。每个 Bot、服务实例和项目分别使用独立状态目录。
2. 先提交构建脚本和验收用例。下例的 CMake 项目编译 main.cpp 和 routes.hpp，目标为 server。tests/check.py 接收程序路径，测试失败须以非零状态退出。这两个实现文件允许由 Agent 新建。
3. 把下面的项目配置保存为仓库外的 /srv/agent/runner.json。按本机安装位置修改路径。这里用两个只读 Codex 会话分别写网络与路由代码，另开无工具的 Claude Code 会话审查。模型程序在开发机运行，需要预先完成各自的登录。

```json
{
  "repo": "/srv/agent/server",
  "branch": "main",
  "state": "/srv/agent/jobs",
  "editable": ["main.cpp", "routes.hpp"],
  "inputs": ["CMakeLists.txt", "tests/check.py"],
  "publish_inputs": ["CMakeLists.txt"],
  "planner": ["codex", "exec", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral", "-"],
  "agents": {
    "network": ["codex", "exec", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral", "-"],
    "routes": ["codex", "exec", "--sandbox", "read-only", "--skip-git-repo-check", "--ephemeral", "-"]
  },
  "reviewer": ["claude", "--print", "--no-session-persistence", "--tools", "", "--strict-mcp-config", "--output-format", "text"],
  "parallel": 2,
  "repairs": 3,
  "model_timeout": 240,
  "timeout": 180,
  "build": [
    ["cmake", "-S", "/src", "-B", "/build"],
    ["cmake", "--build", "/build", "-j", "2"],
    ["python3", "/src/tests/check.py", "/build/server"]
  ],
  "artifacts": ["server"]
}
```

`planner` 可省略，此时首个开发角色负责所有可编辑文件。配置后最多分成 8 个互不重叠的子任务，同时执行 1 至 4 个。所有开发者拿到同一份需求、代码和分工，各自在独立 Git 工作树内落盘。文件归属冲突直接终止。首个开发角色根据失败诊断修复，默认 2 轮，上限 5 轮。每次改动都重新构建、执行验收，再交给审查者。审查者拒绝也消耗修复额度。

`editable` 中的 UTF-8 源码会发送给模型并随包交付。`inputs` 从固定 Git 提交读取，只用于构建，其中只有 `publish_inputs` 会随包交付。编译错误和测试输出末尾会发送给修复模型。每份清单只支持普通文件，路径相对仓库根目录，禁止隐藏目录、软链和通配符。请只指定允许模型或群成员查看的文件。

## 连接 Bot

按 [Bot 接入指南](../../rust/bot/README.md) 配置密钥、URL 和群绑定，允许接收、发送和上传附件。服务端需要可用的对象存储。先升级服务端以支持 Paused 上报。把以下配置写入 /srv/agent/bridge.json，并替换仓库路径、群号 42 和发起人 7。

```json
{
  "state": "/srv/agent/bridge-state.json",
  "default": "dev",
  "report_state": true,
  "sessions": {
    "dev": {
      "adapter": "runner",
      "program": "/usr/bin/python3",
      "args": ["-B", "/srv/chat/ops/runner/run.py", "/srv/agent/runner.json"],
      "stream": true,
      "timeout_seconds": 2400
    }
  },
  "groups": {"42": {"users": [7], "sessions": ["dev"]}}
}
```

```sh
chat-bot me
chat-bot bridge /srv/agent/bridge.json
```

需要执行前审批时，把 `require_approval` 设为 true。常驻运行时才可在执行中暂停和取消。不要把长期使用的密钥、状态或配置放入工作树、附件目录或工具链挂载目录。

## 提交和验收

在群里发 `@dev 实现本机 HTTP 服务，支持 GET /health 和 POST /echo。network 负责连接，routes 负责路由。`。进度在同一条消息更新。审核通过后下载 delivery.zip，检查 source、changes.patch、report.json 中的提交、验收结果和审查意见。配置了 artifacts 时，build 目录包含指定产物。

| 发送位置 | 示例 | 效果 |
| --- | --- | --- |
| 原会话 | `@dev /pause 123` | 停止本轮子进程，保留已完成的开发结果 |
| 原会话 | `@dev /resume 123` | 从检查点恢复，重新执行中断步骤，保留修复额度 |
| 原会话 | `@dev /cancel 123` | 取消任务，已开始的合并不能取消 |
| 原会话 | `@dev /retry 123` | 手动重试失败的任务，补发时复用原交付包和幂等键 |
| 原会话 | `@dev /continue 123 补充超时处理` | 在上一版本上修改并重新验收，使用新任务号 |
| Bot 所有者私聊 | `/merge 123` | 只合并仍处于待确认状态的版本 |

恢复、重试或修改后，用回复里显示的新任务号。私聊省略 @dev。目标分支有新提交或工作区有未提交变更时，合并会停止。工作区有改动时先保护这些改动，再重新确认。基线变化时在最新分支重新发起任务。已确认合并的本地附件缓存会删除。未确认的包、源码检查点和失败诊断留在项目状态目录供恢复使用。

## Qt 截图与运行边界

在构建镜像内准备 Qt、Xvfb、xauth 和测试脚本依赖。让测试脚本在虚拟桌面操作程序并校验 PNG。给 build 加入以下命令，并在配置顶层设置 `"preview": "preview.png"`。测试必须在 /build 生成此文件。截图最多 8 MiB，交付 ZIP 最多 128 MiB。

```json
["xvfb-run", "-a", "-s", "-screen 0 1280x800x24 -nolisten tcp", "python3", "/src/tests/gui.py", "/build/framegrab"]
```

构建和测试运行在独立命名空间中，只能访问回环网络、只读 /src、系统工具和当前任务的 /build。命令之间共享 /build，每步重建 /tmp。非系统工具链可用顶层 `mounts` 指定只读绝对路径，用 `env` 传入 CMAKE_PREFIX_PATH 等变量。所有挂载和环境值都对生成的程序可见，不能包含凭据。无法建立隔离环境时任务失败。

单轮构建的总时限由 timeout 控制，单次模型由 model_timeout 控制，bridge 的 timeout_seconds 限制整个任务。单步输出最多 4 MiB，单进程地址空间上限 3 GiB，单文件上限 256 MiB。进程数限制按 Linux 用户计算。若要约束整个任务的总内存或磁盘，请另外配置系统服务或容器配额。

模型命令由本地管理员配置。程序从标准输入读取一个 JSON 对象，其中 role 为 plan、develop、repair 或 review，instruction 给出对应输出格式。标准输出只能有一个 JSON 对象。JSON 解析失败时自动重试一次，仍无法解析则停止交付。模型程序没有 Bot 密钥，但能够使用自身登录配置。请使用无工具或只读的受信程序。群消息和模型输出均不能增加构建命令、挂载路径或交付范围。
