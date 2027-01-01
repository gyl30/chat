#!/usr/bin/env bash
set -euo pipefail
unset PYTHONOPTIMIZE
build=$(realpath -m "${1:?usage: linux.sh RELEASE_BUILD_DIRECTORY}")
cd "$(dirname "$0")/../.."
if [[ -f "$build/CMakeCache.txt" ]] && ! grep -Fxq 'CMAKE_BUILD_TYPE:STRING=Release' "$build/CMakeCache.txt"; then
    echo '请使用独立的 Release 构建目录' >&2
    exit 2
fi
export CC=${CC:-gcc-16} CXX=${CXX:-g++-16} PYTHONDONTWRITEBYTECODE=1
python3 ops/lint.py
cmake -S . -B "$build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_EXPORT_COMPILE_COMMANDS=ON -DCHAT_BUILD_CLIENT=ON
cmake --build "$build" --target server sdk client -j "${JOBS:-8}"
export CHAT_TEST_SERVER="$build/server"
if [[ -n ${CHAT_ICED_BIN:-} ]]; then
    python3 ops/acceptance/ui_suite.py --qt "$build/qt/client" --iced "$CHAT_ICED_BIN" --server "$CHAT_TEST_SERVER"
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
python3 ops/acceptance/build_probe.py "$build" "$work/statement-probe" ops/acceptance/sqlite_statement_probe.cpp
"$work/statement-probe"
python3 ops/acceptance/build_probe.py "$build" "$work/grouped-write-probe" ops/acceptance/grouped_write_probe.cpp server
"$work/grouped-write-probe" "$work"
python3 ops/acceptance/build_probe.py "$build" "$work/probe"
python3 ops/acceptance/build_probe.py "$build" "$work/sdk-probe" ops/acceptance/sdk_sync_probe.cpp
python3 ops/acceptance/sdk_sync.py "$work/sdk-probe"
python3 ops/acceptance/local_copy.py "$work/probe"
python3 ops/acceptance/login_sessions.py "$work/probe"
python3 ops/acceptance/group_governance.py
python3 ops/acceptance/group_delivery.py
python3 ops/acceptance/message_threads.py
python3 ops/acceptance/bot_groups.py
python3 ops/acceptance/bot_management.py
python3 ops/acceptance/bots.py
python3 ops/acceptance/group_moderation.py "$work/probe"
python3 ops/acceptance/privacy_join.py "$work/probe"
python3 ops/acceptance/ordering.py "$work/probe"
python3 ops/acceptance/clear.py
python3 ops/acceptance/sync.py
python3 ops/acceptance/parallel_requests.py
python3 ops/acceptance/invariants.py 1 5 100
python3 ops/acceptance/properties.py 1
python3 ops/acceptance/clear_reconnect.py "$work/probe"
python3 ops/acceptance/search_filters.py
python3 ops/acceptance/server_perf.py "$CHAT_TEST_SERVER" --rows 1200 --direct 101 --samples 1 --warmup 0 \
    --case sync --case history_page --case history_before --case history_after --case history_around
python3 ops/acceptance/reading_navigation.py "$work/probe"
python3 ops/acceptance/read_receipts.py "$work/probe"
python3 ops/acceptance/history.py "$work/probe"
python3 ops/acceptance/captions.py
python3 ops/acceptance/live_history.py "$work/probe"
python3 ops/acceptance/drafts.py "$work/probe"
python3 ops/acceptance/draft_sync.py "$work/probe"
python3 ops/acceptance/user_blocks.py "$work/probe"
python3 ops/acceptance/account_deletion.py "$work/probe"
python3 ops/acceptance/schema_version.py
python3 ops/acceptance/voice_messages.py
python3 ops/acceptance/voice_desktop.py "$work/probe"
python3 ops/acceptance/deep_reply.py "$work/probe"
python3 ops/acceptance/inflight_notifications.py
python3 ops/acceptance/connection_limit.py "$work/probe"
python3 ops/acceptance/downloads.py "$work/probe"
python3 ops/acceptance/downloads.py "$work/probe" --stalls
dbus-run-session -- python3 ops/acceptance/recovery.py "$work/probe"
python3 ops/acceptance/desktop.py "$work/probe"
python3 ops/acceptance/desktop.py "$work/probe" contacts
python3 ops/acceptance/desktop.py "$work/probe" transfer-order
python3 ops/acceptance/conversation_folders.py "$work/probe"
python3 ops/acceptance/bulk_read.py
python3 ops/acceptance/user_profiles.py "$work/probe"
python3 ops/acceptance/group_profiles.py "$work/probe"
python3 ops/acceptance/profile_media.py "$work/probe"
python3 ops/acceptance/folder_interaction.py "$work/probe"
python3 ops/acceptance/dialog_lifecycle.py "$work/probe"
python3 ops/acceptance/offline_compose.py "$work/probe"
python3 ops/acceptance/message_selection.py "$work/probe"
python3 ops/acceptance/message_interactions.py "$work/probe"
python3 ops/acceptance/avatars.py "$work/probe"
python3 ops/acceptance/bookmarks.py --probe "$work/probe"
python3 ops/acceptance/build_probe.py "$build" "$work/content-probe" ops/acceptance/message_content_probe.cpp
mkdir -p "$work/content-data" "$work/content-config"
QT_SCALE_FACTOR=1 QT_QPA_PLATFORM=offscreen XDG_DATA_HOME="$work/content-data" XDG_CONFIG_HOME="$work/content-config" "$work/content-probe"
python3 ops/acceptance/build_probe.py "$build" "$work/capture-probe" ops/acceptance/screen_capture_probe.cpp
mkdir -p "$work/capture-data" "$work/capture-config"
QT_SCALE_FACTOR=1 QT_QPA_PLATFORM=offscreen XDG_DATA_HOME="$work/capture-data" XDG_CONFIG_HOME="$work/capture-config" "$work/capture-probe"
python3 ops/acceptance/message_content.py "$work/probe"
python3 ops/acceptance/mention_all.py
python3 ops/acceptance/bundles.py "$work/probe"
python3 ops/acceptance/polls.py "$work/probe"
python3 ops/acceptance/content_races.py "$work/probe"
