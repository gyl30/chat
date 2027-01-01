import ast
import io
import re
import subprocess
import sys
import tokenize
from pathlib import Path

sys.dont_write_bytecode = True

from lint_naming import naming, overrides

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ("common", "src", "client/src", "client/include", "qt/src", "qt/screenshot", "ops/acceptance")
RPC_ERRORS = "client/include/chat/rpc_error.hpp"
TEXT_RULES = "client/include/chat/text.hpp"
RESERVED_NAMES = ("我的好友", "未分组")
EXCEPTION_ALLOWED = {
    ("client/src/websocket.cpp", "try"): 1,
    ("client/src/websocket.cpp", "catch"): 1,
    ("src/server.cpp", "try"): 1,
    ("src/server.cpp", "catch"): 1,
}


def code_and_comments(text):
    code = []
    comments = []
    i = 0
    line = 1
    n = len(text)
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
            code.append(c)
            i += 1
        elif text.startswith("//", i) or text.startswith("/*", i):
            comments.append(line)
            end = text.find("\n", i) if text.startswith("//", i) else text.find("*/", i) + 2
            end = n if end <= 1 else end
            line += text.count("\n", i, end)
            code.append("\n" * text.count("\n", i, end))
            i = end
        elif c == "R" and text.startswith('"', i + 1) and not (i and (text[i - 1].isalnum() or text[i - 1] == "_")):
            delimiter = text[i + 2 : text.index("(", i + 2)]
            end = text.index(")" + delimiter + '"', i) + len(delimiter) + 2
            line += text.count("\n", i, end)
            code.append(' ""' + "\n" * text.count("\n", i, end))
            i = end
        elif c in "\"'" and not (c == "'" and i and text[i - 1].isalnum()):
            j = i + 1
            while j < n and text[j] != c:
                j += 2 if text[j] == "\\" else 1
            code.append(c + c)
            i = j + 1
        else:
            code.append(c)
            i += 1
    return "".join(code), comments


def tracked(*paths):
    listed = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", *paths],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout.split()
    return sorted(p for p in listed if not p.startswith("third/") and (ROOT / p).exists())


def files():
    return [p for p in tracked(*SOURCES) if p.endswith((".cpp", ".hpp", ".h"))]


def script_comments():
    problems = []
    for path in tracked("*.py"):
        text = (ROOT / path).read_text(encoding="utf-8")
        for token in tokenize.generate_tokens(io.StringIO(text).readline):
            if token.type == tokenize.COMMENT and not (token.start[0] == 1 and token.string.startswith("#!")):
                problems.append(f"{path}:{token.start[0]}: 第一方代码不写注释")
        for node in ast.walk(ast.parse(text)):
            if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)) and ast.get_docstring(node) is not None:
                problems.append(f"{path}:{node.body[0].lineno}: 第一方代码不写 docstring")
    for path in tracked("*.sh", "*.cmake", "CMakeLists.txt", "*/CMakeLists.txt"):
        for number, line in enumerate((ROOT / path).read_text(encoding="utf-8").split("\n"), 1):
            if line.lstrip().startswith("#") and not (number == 1 and line.startswith("#!")):
                problems.append(f"{path}:{number}: 第一方代码不写注释")
    for path in tracked("*.qss"):
        for number, line in enumerate((ROOT / path).read_text(encoding="utf-8").split("\n"), 1):
            if "/*" in line:
                problems.append(f"{path}:{number}: 第一方代码不写注释")
    return problems


REQUIRED_METHODS = {
    "authenticate", "begin_attachment", "cancel_attachment", "change_password", "confirm_attachment",
    "create_channel", "delete_account", "delete_channel", "dissolve_group", "finish_attachment",
    "get_attachment", "get_forwarded_messages", "group_governance", "list_channels", "list_login_sessions", "resume_session",
    "revoke_login_session", "send_message", "set_group_member_mute", "set_group_mute",
}
ACCEPTANCE_ENTRIES = {
    "account_deletion.py", "avatars.py", "bookmarks.py", "bulk_read.py", "bundles.py", "captions.py",
    "bot_groups.py", "bot_management.py", "bots.py", "message_threads.py",
    "channels.py", "clear.py", "clear_reconnect.py", "connection_limit.py", "content_races.py",
    "conversation_folders.py", "deep_reply.py", "desktop.py", "dialog_lifecycle.py", "downloads.py",
    "draft_sync.py", "drafts.py", "folder_interaction.py", "group_delivery.py", "group_governance.py", "group_moderation.py", "group_profiles.py",
    "grouped_write_probe.cpp",
    "history.py", "history_filter_perf.py", "inflight_notifications.py", "invariants.py", "live_history.py",
    "local_copy.py", "login_sessions.py", "mention_all.py", "message_content.py", "message_content_probe.cpp",
    "message_interactions.py", "message_selection.py", "offline_compose.py", "ops_faults.py", "ordering.py", "parallel_requests.py",
    "polls.py", "privacy_join.py", "profile_media.py", "properties.py", "qt_channels.py",
    "read_receipts.py", "reading_navigation.py", "recovery.py", "rust_interop.py",
    "schema_version.py", "screen_capture_probe.cpp", "sdk_sync.py", "sdk_sync_probe.cpp", "search_bench.py", "search_filters.py",
    "server_perf.py",
    "sqlite_statement_probe.cpp", "sync.py", "ui_suite.py", "ui_targets.py", "user_blocks.py", "user_profiles.py", "voice_desktop.py", "voice_messages.py",
    "wal.py",
}


def check_contracts():
    problems = []
    server = "\n".join(p.read_text(encoding="utf-8") for d in ("src", "client/include") for p in (ROOT / d).rglob("*.[ch]pp"))
    for method in sorted(REQUIRED_METHODS):
        if f'"{method}"' not in server:
            problems.append(f"服务端缺少协议方法 {method}")
    for code in ("-32016", "-32017", "-32022"):
        if code not in server and code[1:] not in server:
            problems.append(f"服务端缺少错误码 {code}")
    directory = ROOT / "ops/acceptance"
    script = (directory / "linux.sh").read_text(encoding="utf-8")
    invoked = set(re.findall(r"ops/acceptance/([a-z_0-9]+\.(?:py|cpp|sh))", script))
    for name in sorted(ACCEPTANCE_ENTRIES | invoked):
        if not (directory / name).is_file():
            problems.append(f"缺少验收入口 ops/acceptance/{name}")
    for name in sorted(invoked - ACCEPTANCE_ENTRIES - {"build_probe.py"}):
        problems.append(f"linux.sh 运行的 {name} 未列入验收入口表")
    return problems


COMPONENTS = (
    ("common/", ("common",), False),
    ("client/", ("client/src", "client/include", "client/include/chat", "common"), True),
    ("qt/screenshot/", ("qt/screenshot",), False),
    ("qt/src/", ("qt/src", "qt/screenshot", "common"), True),
    ("src/", ("src", "common"), True),
)
QUOTED_ROOTS = ("common", "src", "client/src", "client/include", "client/include/chat", "qt/src", "qt/screenshot")


def dependencies(path, text):
    problems = []
    for prefix, allowed, public in COMPONENTS:
        if not path.startswith(prefix):
            continue
        for header in re.findall(r'#include "([^"]+)"', text):
            local = (ROOT / path).parent / header
            found = [root for root in QUOTED_ROOTS if (ROOT / root / header).is_file()]
            if not local.is_file() and found and not any(root in allowed for root in found):
                problems.append(f"{path}: 不得包含 {'/'.join([found[0], header])}，{prefix} 只依赖 {', '.join(allowed)}")
        if not public and re.search(r"#include <chat/", text):
            problems.append(f"{path}: common 不依赖 SDK 公共头")
        break
    return problems


def layering(path, code, text):
    problems = dependencies(path, text)
    handler = re.fullmatch(r"src/(\w+_request|chat_session\w*)\.cpp", path)
    if handler and re.search(r"\b(prepare|exec)\(|R\"SQL\(", code):
        problems.append(f"{path}: 接口层不直接访问 SQLite，查询放到对应的 *_store")
    if handler and '"Server error"' in text:
        problems.append(f"{path}: 服务器错误使用 serialize_json_rpc_server_error")
    if handler and re.search(r'R"\(\{"|"\{\\"', text):
        problems.append(f"{path}: 接口层不手写 JSON 对象，使用 serialize_json_rpc_field/serialize_json_rpc_value")
    if re.fullmatch(r"src/\w+_store\.(cpp|hpp)", path) and re.search(r'#include "(chat_session|json_rpc)\.hpp"', text):
        problems.append(f"{path}: 存储层不依赖会话与 JSON-RPC 层")
    return problems


def header_cycles(sources):
    graph = {}
    for path, text in sources.items():
        if path.endswith(".hpp"):
            parent = (ROOT / path).parent
            graph[path] = [
                str((parent / header).relative_to(ROOT))
                for header in re.findall(r'#include "([^"]+\.hpp)"', text)
                if (parent / header).is_file()
            ]
    problems, state = [], {}

    def visit(node, trail):
        state[node] = 1
        for nxt in graph.get(node, ()):
            if state.get(nxt) == 1:
                problems.append("头文件循环包含: " + " -> ".join(trail[trail.index(nxt):] + [nxt]))
            elif nxt not in state:
                visit(nxt, trail + [nxt])
        state[node] = 2

    for node in graph:
        if node not in state:
            visit(node, [node])
    return problems


def lint():
    problems = check_contracts() + script_comments()
    sources = {path: (ROOT / path).read_text(encoding="utf-8") for path in files()}
    codes = {path: code_and_comments(text) for path, text in sources.items()}
    overridden = overrides(code for code, _ in codes.values())
    problems += header_cycles(sources)
    for path, text in sources.items():
        code, comments = codes[path]
        problems += naming(path, code, overridden)
        for line in comments:
            problems.append(f"{path}:{line}: 第一方代码不写注释")
        for word in ("throw", "try", "catch"):
            count = len(re.findall(rf"\b{word}\b", code))
            if count > EXCEPTION_ALLOWED.get((path, word), 0):
                problems.append(f"{path}: 第一方代码不使用 {word}")
        if path != RPC_ERRORS and re.search(r"-32[0-7]\d\d\b", code):
            problems.append(f"{path}: JSON-RPC 错误码只在 {RPC_ERRORS} 中定义，使用 chat::rpc_error")
        if path not in (TEXT_RULES, "src/schema.cpp") and any(name in code for name in RESERVED_NAMES):
            problems.append(f"{path}: 保留分组名只在 {TEXT_RULES} 中定义，使用 chat::kDefaultFriendGroup 或 chat::kUngroupedFolder")
        problems += layering(path, code, text)
        if path.startswith("src/") and path not in ("src/json_rpc.hpp", "src/json_rpc.cpp") and re.search(r'jsonrpc\\?"\s*:\s*\\?"2\.0|"2\.0"', text):
            problems.append(f"{path}: JSON-RPC 信封只在 src/json_rpc.hpp/.cpp 中构造，使用 json_rpc_notification")
        if path.endswith((".hpp", ".h")):
            guard = "CHAT_" + re.sub(r"[^A-Za-z0-9]", "_", path).upper()
            if not re.match(rf"#ifndef {guard}\n#define {guard}\n", text) or not text.rstrip().endswith("#endif"):
                problems.append(f"{path}: 头文件以 #ifndef/#define {guard} 开头并以 #endif 结尾")
            if re.search(r"\busing\s+namespace\b", code):
                problems.append(f"{path}: 头文件中不使用 using namespace")
    return problems


if __name__ == "__main__":
    found = lint()
    print("\n".join(found))
    sys.exit(1 if found else 0)
