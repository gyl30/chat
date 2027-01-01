find_package(Qt6 6.5 REQUIRED COMPONENTS Multimedia Svg Widgets)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    find_package(Qt6 6.5 OPTIONAL_COMPONENTS DBus)
endif()
add_subdirectory(screenshot)
add_subdirectory("${PROJECT_SOURCE_DIR}/third/emoji-segmenter" "${PROJECT_BINARY_DIR}/third/emoji-segmenter" EXCLUDE_FROM_ALL)

add_executable(client
    src/main.cpp
    src/avatar.cpp
    src/empty_state.cpp
    src/profile_controls.cpp
    src/profile_media.cpp
    src/profile_media.hpp
    src/attachment_dialog.cpp
    src/download_tasks.cpp
    src/file_presentation.cpp
    src/download_tasks.hpp
    src/attachment_dialog.hpp
    src/avatar.hpp
    src/message_preview.cpp
    src/bookmarks_dialog.cpp
    src/chat_history_dialog.cpp
    src/chat_history_dialog.hpp
    src/join_group_dialog.cpp
    src/join_group_dialog.hpp
    src/sidebar_header.cpp
    src/sidebar_header.hpp
    src/sidebar_search.cpp
    src/sidebar_search.hpp
    src/microphone_input.cpp
    src/microphone_input.hpp
    src/voice_player.cpp
    src/voice_player.hpp
    src/voice_presentation.cpp
    src/voice_presentation.hpp
    src/voice_record_bar.cpp
    src/voice_record_bar.hpp
    src/voice_recorder.cpp
    src/voice_recorder.hpp
    src/smooth_scroll.cpp
    src/smooth_scroll.hpp
    src/outgoing_queue.cpp
    src/outgoing_queue.hpp
    src/edit_message_dialog.cpp
    src/edit_message_dialog.hpp
    src/profile_dialog.cpp
    src/read_details_dialog.cpp
    src/read_details_dialog.hpp
    src/profile_dialog.hpp
    src/conversation_list.cpp
    src/conversation_list.hpp
    src/reading_navigator.cpp
    src/reading_navigator.hpp
    src/chat_background.cpp
    src/chat_header.cpp
    src/chat_header.hpp
    src/bot_commands.cpp
    src/bot_commands.hpp
    src/message_composer.cpp
    src/compose_images.cpp
    src/compose_images.hpp
    src/pinned_message_bar.cpp
    src/pinned_message_button.hpp
    src/pinned_message_bar.hpp
    src/message_selection_bar.cpp
    src/message_selection_bar.hpp
    src/message_composer.hpp
    src/bot_dialog.cpp
    src/bot_dialog.hpp
    src/bot_bindings_dialog.cpp
    src/bot_bindings_dialog.hpp
    src/publish_dialog.cpp
    src/publish_dialog.hpp
    src/channel_dialog.cpp
    src/chat_widget.cpp
    src/chat_widget.hpp
    src/add_contact_dialog.cpp
    src/add_contact_dialog.hpp
    src/contacts_panel.cpp
    src/contacts_panel.hpp
    src/friend_action.hpp
    src/groups_panel.cpp
    src/groups_panel.hpp
    src/toast.cpp
    src/popup_effect.cpp
    src/popup_effect.hpp
    src/popup_layer.cpp
    src/popup_layer.hpp
    src/setting_row.cpp
    src/setting_row.hpp
    src/toggle_switch.cpp
    src/toggle_switch.hpp
    src/toast.hpp
    src/conversation_dialogs.cpp
    src/conversation_dialogs.hpp
    src/forward_dialog.cpp
    src/forward_dialog.hpp
    src/create_group_dialog.cpp
    src/create_group_dialog.hpp
    src/clipboard_image.cpp
    src/client_bridge.cpp
    src/client_bridge_channels.cpp
    src/client_bridge_transfers.cpp
    src/client_bridge_blocks.cpp
    src/blocked_users.cpp
    src/blocked_users_dialog.cpp
    src/client_bridge.hpp
    src/sdk_conversion.cpp
    src/sdk_conversion.hpp
    src/conversation_data.hpp
    src/conversation_delegate.cpp
    src/conversation_delegate.hpp
    src/conversation_model.cpp
    src/conversation_model.hpp
    src/emoji_panel.cpp
    src/emoji_panel.hpp
    src/emoji_segments.cpp
    src/emoji_segments.hpp
    src/emoji_text.cpp
    src/emoji_text.hpp
    src/dialog_intro.cpp
    src/dialog_intro.hpp
    src/join_requests_view.cpp
    src/join_requests_view.hpp
    src/pending_request.hpp
    src/friend_action.cpp
    src/friend_action.hpp
    src/list_dialog.cpp
    src/list_dialog.hpp
    src/list_search.cpp
    src/list_search.hpp
    src/motion.cpp
    src/motion.hpp
    src/navigation_drawer.cpp
    src/navigation_drawer.hpp
    src/request_banner.cpp
    src/request_banner.hpp
    src/request_row.cpp
    src/request_row.hpp
    src/group_dialog.cpp
    src/group_dialog.hpp
    src/group_governance_view.cpp
    src/group_governance_view.hpp
    src/member_data.hpp
    src/icons.cpp
    src/icons.hpp
    src/keyboard_focus.cpp
    src/keyboard_focus.hpp
    src/loading_indicator.cpp
    src/loading_indicator.hpp
    src/desktop_notifier.cpp
    src/desktop_notifier.hpp
    src/login_page.cpp
    src/login_page.hpp
    src/main_window.cpp
    src/registration_dialog.cpp
    src/registration_dialog.hpp
    src/reconnect_controller.cpp
    src/reconnect_controller.hpp
    src/main_window.hpp
    src/message_data.hpp
    src/message_clipboard.cpp
    src/message_clipboard.hpp
    src/message_markdown.cpp
    src/message_text.cpp
    src/message_text.hpp
    src/bundle_dialog.cpp
    src/create_poll_dialog.cpp
    src/poll_results.cpp
    src/message_links.cpp
    src/message_card.cpp
    src/message_delegate.cpp
    src/message_delegate.hpp
    src/message_list_view.cpp
    src/message_menu.cpp
    src/message_thread.cpp
    src/message_thread.hpp
    src/message_list_view.hpp
    src/message_model.cpp
    src/message_model.hpp
    src/message_notifications.cpp
    src/message_notifications.hpp
    src/message_images.cpp
    src/message_images.hpp
    src/presence.hpp
    src/presence_data.hpp
    src/settings_dialog.cpp
    src/settings_dialog.hpp
    src/login_sessions_dialog.cpp
    src/login_sessions_dialog.hpp
    src/account_deletion_dialog.cpp
    src/account_deletion_dialog.hpp
    src/theme.cpp
    src/theme.hpp
    src/theme_manager.cpp
    src/theme_manager.hpp
    src/theme_metrics.cpp
    src/theme_metrics.hpp
    src/title_bar.cpp
    src/title_bar.hpp
    src/tool_tips.cpp
    src/tool_tips.hpp
    src/ui_scale.cpp
    src/ui_scale.hpp
    src/window_frame.cpp
    src/window_frame.hpp
    src/user_data.hpp
    src/user_delegate.cpp
    src/user_delegate.hpp
    src/friend_list_model.cpp
    src/friend_list_model.hpp
    src/user_model.cpp
    src/user_model.hpp
)

qt_add_resources(client chat_patterns
    PREFIX "/chat-background"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}/resources/chat-background"
    FILES resources/chat-background/linework.svg
)

qt_add_resources(client chat_app_icon
    PREFIX "/app"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}/resources/app"
    FILES resources/app/chat.svg
)

if(WIN32)
    target_sources(client PRIVATE resources/app/chat.rc)
elseif(APPLE)
    target_sources(client PRIVATE resources/app/chat.icns)
    set_source_files_properties(resources/app/chat.icns PROPERTIES MACOSX_PACKAGE_LOCATION Resources)
    set_target_properties(client PROPERTIES
        MACOSX_BUNDLE_ICON_FILE chat.icns
        MACOSX_BUNDLE_INFO_PLIST "${CMAKE_CURRENT_SOURCE_DIR}/resources/app/Info.plist.in")
endif()

qt_add_resources(client chat_bot_commands
    PREFIX "/chat"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}/../common"
    FILES "${CMAKE_CURRENT_SOURCE_DIR}/../common/bot_commands.tsv"
          "${CMAKE_CURRENT_SOURCE_DIR}/../common/agent_phases.tsv")

qt_add_resources(client chat_icons
    PREFIX "/icons"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}/resources/icons"
    FILES
        resources/icons/bell.svg
        resources/icons/hide.svg
        resources/icons/unread.svg
        resources/icons/list.svg
        resources/icons/eye.svg
        resources/icons/list-checks.svg
        resources/icons/circle-check.svg
        resources/icons/reply.svg
        resources/icons/forward.svg
        resources/icons/select.svg
        resources/icons/edit.svg
        resources/icons/trash.svg
        resources/icons/download.svg
        resources/icons/image.svg
        resources/icons/file.svg
        resources/icons/shield.svg
        resources/icons/ban.svg
        resources/icons/palette.svg
        resources/icons/link.svg
        resources/icons/logout.svg
        resources/icons/user-minus.svg
        resources/icons/monitor.svg
        resources/icons/phone.svg
        resources/icons/moon.svg
        resources/icons/attach.svg
        resources/icons/bell-off.svg
        resources/icons/bookmark.svg
        resources/icons/chat.svg
        resources/icons/check.svg
        resources/icons/chevron-down.svg
        resources/icons/chevron-up.svg
        resources/icons/chevron-right.svg
        resources/icons/back.svg
        resources/icons/close.svg
        resources/icons/contacts.svg
        resources/icons/copy.svg
        resources/icons/emoji.svg
        resources/icons/at.svg
        resources/icons/groups.svg
        resources/icons/menu.svg
        resources/icons/mic.svg
        resources/icons/more.svg
        resources/icons/pin.svg
        resources/icons/plus.svg
        resources/icons/poll.svg
        resources/icons/screenshot.svg
        resources/icons/search.svg
        resources/icons/send.svg
        resources/icons/settings.svg
        resources/icons/user-plus.svg
        resources/icons/window-maximize.svg
        resources/icons/window-minimize.svg
        resources/icons/window-restore.svg
)

set_target_properties(client PROPERTIES AUTOMOC ON WIN32_EXECUTABLE ON MACOSX_BUNDLE ON)
target_compile_options(client PRIVATE -Wall -Wextra -Wpedantic $<$<CXX_COMPILER_ID:GNU>:-Wno-maybe-uninitialized>)
target_include_directories(client PRIVATE "${chat_unicode_include}")

target_link_libraries(client
    PRIVATE
        sdk
        chat_common
        chat_screenshot
        Qt6::Multimedia
        Qt6::Svg
        Qt6::Widgets
        spdlog::spdlog_header_only
        utf8proc::utf8proc
        emoji_scanner
)

if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    if(TARGET Qt6::DBus)
        target_link_libraries(client PRIVATE Qt6::DBus)
        target_compile_definitions(client PRIVATE CHAT_HAVE_DBUS)
    endif()
    find_library(chat_xcb_library NAMES xcb)
    find_path(chat_xcb_include NAMES xcb/xcb.h)
    if(chat_xcb_library AND chat_xcb_include)
        target_link_libraries(client PRIVATE "${chat_xcb_library}")
        target_compile_definitions(client PRIVATE CHAT_HAVE_XCB)
    endif()
    configure_file(io.github.gyl30.Chat.desktop.in io.github.gyl30.Chat.desktop @ONLY)
    configure_file(resources/app/chat.svg io.github.gyl30.Chat.svg COPYONLY)
endif()

set(chat_theme_files common.qss metrics.json daylight.qss daylight.json midnight.qss midnight.json xp.qss xp.json platinum.qss platinum.json aqua.qss aqua.json)
foreach(theme_file IN LISTS chat_theme_files)
    configure_file("${CMAKE_CURRENT_SOURCE_DIR}/themes/${theme_file}"
                   "${CMAKE_CURRENT_BINARY_DIR}/themes/${theme_file}" COPYONLY)
endforeach()
