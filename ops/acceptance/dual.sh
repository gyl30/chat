#!/usr/bin/env bash
set -euo pipefail
unset PYTHONOPTIMIZE
build=$(realpath "${1:?usage: dual.sh CMAKE_BUILD_DIRECTORY [CARGO_RELEASE_DIRECTORY]}")
release=$(realpath "${2:-${CARGO_TARGET_DIR:-target}/release}")
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1 CHAT_BOT_BIN="$release/chat-bot"
cpp=$build/server
rust=$release/chat-server
ui=(--qt "$build/qt/client" --iced "$release/chat-desktop")
for file in "$cpp" "$rust" "$CHAT_BOT_BIN" "$release/chat-update" "$build/qt/client" "$release/chat-desktop"; do
    [[ -x "$file" ]] || { echo "缺少可执行文件 $file" >&2; exit 2; }
done
python3 ops/acceptance/rust_interop.py --cpp "$cpp" --rust "$rust"
python3 ops/acceptance/agents.py --cpp "$cpp" --rust "$rust" --bot "$CHAT_BOT_BIN"
for server in "$cpp" "$rust"; do
    export CHAT_TEST_SERVER="$server"
    restart="$cpp"
    if [[ "$server" == "$cpp" ]]; then restart="$rust"; fi
    CHAT_RESTART_SERVER="$restart" python3 ops/acceptance/bot_mentions.py
    for test in bots bot_management bot_groups; do
        python3 "ops/acceptance/$test.py"
    done
    python3 ops/acceptance/ui_suite.py "${ui[@]}" --server "$server" --restart-server "$restart" --case bot --case sending
    python3 ops/acceptance/desktop_updates.py "${ui[@]}" --server "$server" --updater "$release/chat-update"
done
