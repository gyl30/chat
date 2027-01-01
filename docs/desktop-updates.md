# 在 Tailscale 内更新 Linux 桌面客户端

`chat-update` 负责启动 Qt 或 Iced。启动时先打开本地客户端，然后在后台检查更新，之后每 6 小时检查一次。下载完成后，下次启动才会试用新版本。正在运行的窗口保持打开，离线也能启动。直接运行原来的客户端会跳过更新器。

本文适用于 Linux x86_64 上的 C++、Rust 服务端和两款 Linux 客户端。Qt 的运行库和插件仍由本机提供。iOS、更新器自身、聊天服务进程都不随桌面包更新。

## 准备发布机

在仓库根目录构建。发布机应与目标客户端使用相同的平台和兼容的系统运行库。Qt 的构建环境需已配置好编译器和 Qt 路径。

```bash
cargo build --locked --release -p chat-update -p chat-desktop -p chat-server
cmake -S . -B build -DCHAT_BUILD_CLIENT=ON -DCMAKE_BUILD_TYPE=Release
cmake --build build --target server client
```

## 选择实现

在源码目录用 `ops/chat` 启动，参数顺序为角色、实现、程序参数。默认在 `build/` 和 `target/release/` 中查找程序。自定义构建目录可设置 `CHAT_BUILD_DIR` 和 `CARGO_TARGET_DIR`。

| 角色 | C++ | Rust |
| --- | --- | --- |
| 服务端 | `ops/chat server cpp` | `ops/chat server rust` |
| 桌面端 | `ops/chat desktop cpp` | `ops/chat desktop rust` |

两种服务端沿用相同的 `CHAT_S3_*` 配置。下例中的数据库路径和连接数应沿用现有服务值。启动前先创建更新目录并设置读取权限。若不需要更新下载，省略 `CHAT_UPDATE_DIR`。

```bash
export CHAT_UPDATE_DIR=/usr/local/share/chat-updates
ops/chat server rust 18080 64 /var/lib/chat-server/chat.sqlite --bind 100.90.77.1
```

换服务端时，先正常停止当前服务，再把上面命令的 `rust` 换成 `cpp`。同一数据库只能有一个服务进程。沿用同一份数据库、对象存储和更新目录即可保留聊天记录、附件和已发布版本。两端都支持 `--tls-cert` 和 `--tls-key`。Tailscale 专用部署请显式指定 `--bind`，省略时默认监听 `0.0.0.0`。

源码目录的入口直接启动构建产物。部署时可将 `ops/chat` 复制为安装目录中的 `chat`，与 `server`、`chat-server` 或客户端文件放在一起。桌面端执行 `chat desktop cpp` 或 `chat desktop rust`，两者均接受同一个可选 WebSocket 地址。初始化更新后，同一条命令自动经过更新器。两端在同一用户下共享最近账号、地址、主题等偏好。登录会话和本地未发送任务独立，换客户端前请先完成发送或同步草稿。

## 生成签名密钥

首次发布前生成一对 Ed25519 密钥。私钥只留在发布机，另行安全备份。通过已有可信渠道将公钥提供给每台客户端。切勿从待验证的下载地址自动信任新公钥。

```bash
updater=target/release/chat-update
keys="$HOME/.config/chat-release"
feed="$HOME/.local/share/chat-releases"
install -d -m 700 "$keys" "$feed"
"$updater" keygen --private "$keys/signing.pk8" --public "$keys/verify.pub"
```

## 发布新版本

为每个客户端独立选择递增的正整数。下面用 1 作为第一版。保留发布目录中已有的清单，发布命令会校验旧签名和版本号。仅更新其中一个客户端时只运行对应命令。Qt 包包含程序及 12 个主题文件。

```bash
version=1
"$updater" publish qt --version "$version" --binary build/qt/client \
    --themes qt/themes --private "$keys/signing.pk8" --dir "$feed"
"$updater" publish iced --version "$version" --binary target/release/chat-desktop \
    --private "$keys/signing.pk8" --dir "$feed"
```

在运行新版 C++ 或 Rust 服务的主机上预先创建 `/usr/local/share/chat-updates`。目录由发布管理员控制，服务账号只需读取权限。将服务环境变量 `CHAT_UPDATE_DIR` 设为该绝对路径并重启一次。目录不能是符号链接。未设置此变量时下载接口关闭。后续发布只需同步文件。

下面的例子假设主机为 `100.90.77.1`，当前 SSH 用户有发布权限。先同步按 SHA-256 命名的文件，成功后再原子替换清单。不要使用 `--inplace`。发布时保留旧包，避免中断正在下载的用户。

```bash
dest=100.90.77.1:/usr/local/share/chat-updates/
rsync -pt "$feed"/*.bin "$dest" &&
    rsync -pt "$feed"/*.json "$dest"
```

服务端通过 `GET /api/v1/updates/{name}` 提供清单和文件，无需聊天登录。使用 Tailscale 地址绑定和访问规则限制可下载的设备。签名用于验证来源和内容，不能代替网络访问控制。服务端不接收发布请求，也不需要密钥。每个文件最大 128 MiB，单客户端合计最大 192 MiB。

## 接入已安装的客户端

确认安装目录已有可信的 `chat-qt`、`themes/` 和 `chat-desktop`。下面以未编号的旧版作为版本 0。若基线已编号，请填实际版本号。仅安装一款时，只初始化对应客户端。重复执行相同参数的初始化会保留现有状态，不能借此替换已固定的公钥、地址或基线版本。

```bash
root="$HOME/.local/opt/chat"
install -m 755 ops/chat "$root/chat"
install -m 755 target/release/chat-update "$root/chat-update"
for client in cpp rust; do
    "$root/chat-update" init "$client" --version 0 \
        --public "$keys/verify.pub" --server http://100.90.77.1:18080
    "$root/chat-update" stage "$client"
done
```

发布机已有相同文件时可用 `"$root/chat-update" stage rust --artifacts "$feed"`。更新器从已固定的服务器获取清单并验签，按清单中的 SHA-256 文件名读取本地包，核对大小和摘要后才登记待启动版本。文件缺失或损坏会停止本次更新。普通客户端仍直接下载，单文件超时按大小从 3 分钟延长至最多 30 分钟。

更新地址只接受 Tailscale 或回环 IP 的 HTTP(S) 根地址，禁用代理和重定向。聊天地址照常用 WebSocket。将两个桌面快捷方式的 `Exec` 分别改为下面的内容，替换为本机绝对路径。更新器命令也接受原有的 `qt` 和 `iced`，分别对应 `cpp` 和 `rust`，已有配置无需迁移。

```ini
Exec=/home/gyl/.local/opt/chat/chat desktop cpp ws://100.90.77.1:18080/ws
Exec=/home/gyl/.local/opt/chat/chat desktop rust ws://100.90.77.1:18080/ws
```

## 查询与回退

以下命令以 Qt 为例，切换到 Iced 时将 `cpp` 换成 `rust`。

| 命令 | 作用 |
| --- | --- |
| `chat-update status cpp` | 查看本地基线、当前版、上一版、待试版和最高已接收版本 |
| `chat-update check cpp` | 只下载并验证清单 |
| `chat-update stage cpp` | 立即检查、下载并验证新版本，供下次启动 |
| `chat-update rollback cpp` | 先取消待试版。没有待试版时退回上一版，下次启动生效 |

更新器在安装目录的 `.updates/` 中按客户端分别保存版本及状态。原始安装文件保留。每次启动已下载的程序前都复核签名、平台、文件清单、大小和摘要。新版本须在 20 秒内报告主窗口已打开。启动失败、超时或确认后立即异常退出时，更新器会尝试启动原版本。试运行通过后发生的业务错误需要手动回退。回退只切换程序和主题，不能撤销用户数据变更。

更新器记住最高已接收版本。取消或回退后，重发同一版本不会再次安装。修复后请发布更高版本。若要重新发布旧程序，使用支持窗口回执的构建并签发更高版本号。若更新器本身无法启动，可直接打开最初的 `chat-qt` 或 `chat-desktop`。

## 在本地验收

按 [Linux 桌面端验收](../README.md#linux-桌面端验收) 准备隔离环境，按上文构建后执行以下命令。脚本使用临时密钥、临时服务、回环网络和 Xvfb，验证两个真实窗口、下载中断、文件损坏、版本限制、启动超时和离线恢复。

```bash
python3 -B ops/acceptance/rust_interop.py --cpp build/server --rust target/release/chat-server
for server in build/server target/release/chat-server; do
    python3 -B ops/acceptance/desktop_updates.py --server "$server"
done
```
