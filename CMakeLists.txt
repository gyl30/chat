cmake_minimum_required(VERSION 3.28)

project(chat LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

set(BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(BOOST_CAPY_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(BOOST_CAPY_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(BOOST_CAPY_BUILD_BENCH OFF CACHE BOOL "" FORCE)

set(BOOST_COROSIO_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(BOOST_COROSIO_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(BOOST_COROSIO_BUILD_BENCH OFF CACHE BOOL "" FORCE)

set(BOOST_HTTP_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(BOOST_HTTP_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)

set(WSLAY_CONFIGURE_INSTALL OFF CACHE BOOL "" FORCE)
set(WSLAY_STATIC ON CACHE BOOL "" FORCE)
set(WSLAY_SHARED OFF CACHE BOOL "" FORCE)
set(WSLAY_EXAMPLES OFF CACHE BOOL "" FORCE)
set(WSLAY_TESTS OFF CACHE BOOL "" FORCE)

set(SIMDJSON_EXCEPTIONS OFF CACHE BOOL "" FORCE)
set(SIMDJSON_STATIC_REFLECTION_MODE "OFF" CACHE STRING "" FORCE)

set(SPDLOG_BUILD_EXAMPLE OFF CACHE BOOL "" FORCE)
set(SPDLOG_BUILD_EXAMPLE_HO OFF CACHE BOOL "" FORCE)
set(SPDLOG_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(SPDLOG_BUILD_TESTS_HO OFF CACHE BOOL "" FORCE)
set(SPDLOG_BUILD_BENCH OFF CACHE BOOL "" FORCE)
set(SPDLOG_INSTALL OFF CACHE BOOL "" FORCE)

find_package(Boost 1.92.0 REQUIRED CONFIG COMPONENTS
    assert
    config
    core
    mp11
    system
    throw_exception
    type_traits
    url
    winapi
)

add_subdirectory(third/capy EXCLUDE_FROM_ALL)
add_subdirectory(third/corosio EXCLUDE_FROM_ALL)
add_subdirectory(third/http EXCLUDE_FROM_ALL)
if(CMAKE_CXX_COMPILER_ID MATCHES "Clang")
    get_target_property(http_sources boost_http SOURCES)
    list(FILTER http_sources EXCLUDE REGEX "src/server/serve_index\\.cpp$")
    set_property(TARGET boost_http PROPERTY SOURCES "${http_sources}")
endif()
block()
    get_target_property(http_sources boost_http SOURCES)
    list(REMOVE_ITEM http_sources "${CMAKE_CURRENT_SOURCE_DIR}/third/http/src/json/json_body.cpp")
    set_property(TARGET boost_http PROPERTY SOURCES "${http_sources}")
    foreach(property IN ITEMS LINK_LIBRARIES INTERFACE_LINK_LIBRARIES)
        get_target_property(http_links boost_http ${property})
        list(REMOVE_ITEM http_links Boost::json)
        set_property(TARGET boost_http PROPERTY ${property} "${http_links}")
    endforeach()
endblock()


set(CMAKE_WARN_DEPRECATED OFF CACHE BOOL "" FORCE)
add_subdirectory(third/wslay EXCLUDE_FROM_ALL)
set(CMAKE_WARN_DEPRECATED ON CACHE BOOL "" FORCE)
unset(CMAKE_WARN_DEPRECATED CACHE)

add_subdirectory(third/simdjson EXCLUDE_FROM_ALL)
add_subdirectory(third/spdlog EXCLUDE_FROM_ALL)

find_package(OpenSSL REQUIRED)
find_package(Threads REQUIRED)
add_subdirectory(third/sqlite EXCLUDE_FROM_ALL)
include(cmake/chat_curl.cmake)
add_subdirectory(third/yxml EXCLUDE_FROM_ALL)
option(CHAT_BUILD_CLIENT "Build Qt Widgets client" OFF)
include(cmake/chat_unicode.cmake)

add_library(chat_common STATIC
    common/websocket_handshake.cpp
    common/sqlite_database.cpp
    common/blocking_worker.cpp
    common/curl_transfers.cpp
)
target_include_directories(chat_common PUBLIC common)
target_compile_options(chat_common PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(chat_common
    PUBLIC
        Boost::headers
        Boost::capy
        SQLite::SQLite3
        CURL::libcurl_static
        spdlog::spdlog_header_only
    PRIVATE
        utf8proc::utf8proc
        OpenSSL::Crypto
        Threads::Threads
)

add_library(sdk STATIC
    client/src/attachment_files.cpp
    client/src/avatar_transfer.cpp
    client/src/text_outbox.cpp
    client/src/draft_sync.cpp
    client/src/local_account.cpp
    client/src/local_copy.cpp
    client/src/local_store.cpp
    client/src/message_sync.cpp
    client/src/attachment_transfer.cpp
    client/src/client.cpp
    client/src/server_url.cpp
    client/src/websocket.cpp
)

target_include_directories(sdk PUBLIC client/include)
target_compile_options(sdk PRIVATE -Wall -Wextra -Wpedantic)

target_link_libraries(sdk
    PUBLIC
        Boost::headers
    PRIVATE
        chat_common
        Boost::corosio_openssl
        simdjson::simdjson
        Boost::capy
        Boost::corosio
        Boost::http
        Boost::url
        OpenSSL::Crypto
        Threads::Threads
        wslay
        SQLite::SQLite3
        utf8proc::utf8proc
        spdlog::spdlog_header_only
        CURL::libcurl_static
)

add_subdirectory(third/lodepng EXCLUDE_FROM_ALL)

if(CHAT_BUILD_CLIENT)
    add_subdirectory(qt)
endif()

foreach(schema IN ITEMS server sync list_channels search_scope bind_bot bot_target bot_inbox save_agent message_thread)
    set(sql_file "${CMAKE_CURRENT_SOURCE_DIR}/common/sql/${schema}.sql")
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${sql_file}")
    file(READ "${sql_file}" ${schema}_sql)
endforeach()
configure_file(cmake/server_sql.hpp.in generated/server_sql.hpp @ONLY)

add_executable(server
    src/attachment_access.cpp
    src/upload_store.cpp
    src/attachment_cleanup.cpp
    src/conversation_store.cpp
    src/database.cpp
    src/friendship_store.cpp
    src/group_access_store.cpp
    src/group_governance.cpp
    src/message_changes.cpp
    src/message_history.cpp
    src/message_store.cpp
    src/bundle_store.cpp
    src/bundle_request.cpp
    src/poll_request.cpp
    src/poll_store.cpp
    src/archive_reader.cpp
    src/schema.cpp
    src/sqlite_mentions.cpp
    src/user_store.cpp
    src/attachment_io.cpp
    src/exclusive_file_lock.cpp
    src/s3_objects.cpp
    src/s3_signer.cpp
    src/s3_xml.cpp
    src/main.cpp
    src/user_profile_request.cpp
    src/avatar_request.cpp
    src/avatar_image.cpp
    src/attachment_request.cpp
    src/contact_request.cpp
    src/channel_request.cpp
    src/channel_store.cpp
    src/publish_store.cpp
    src/publish_body.cpp
    src/bot_store.cpp
    src/bot_request.cpp
    src/channel_post.cpp
    src/chat_session.cpp
    src/conversation_request.cpp
    src/group_management_request.cpp
    src/group_invite_request.cpp
    src/group_join_request.cpp
    src/authenticate_request.cpp
    src/login_session_store.cpp
    src/update_message_request.cpp
    src/reaction_request.cpp
    src/conversation_folder_request.cpp
    src/conversation_folder_store.cpp
    src/conversation_preference_request.cpp
    src/member_preference_store.cpp
    src/draft_store.cpp
    src/draft_request.cpp
    src/user_block_store.cpp
    src/user_block_request.cpp
    src/account_store.cpp
    src/account_request.cpp
    src/typing_request.cpp
    src/get_contacts_request.cpp
    src/get_messages_request.cpp
    src/get_presence_request.cpp
    src/mark_read_request.cpp
    src/register_request.cpp
    src/send_message_request.cpp
    src/search_users_request.cpp
    src/password_hash.cpp
    src/invite_attempts.cpp
    src/json_rpc.cpp
    src/online_users.cpp
    src/server.cpp
    src/server_options.cpp
    src/desktop_updates.cpp
    src/sync_request.cpp
    src/tls_config.cpp
    src/websocket.cpp
)

target_include_directories(server PRIVATE src client/include "${CMAKE_CURRENT_BINARY_DIR}/generated")
target_compile_options(server PRIVATE -Wall -Wextra -Wpedantic)

target_link_libraries(server
    PRIVATE
        chat_common
        Boost::corosio_openssl
        OpenSSL::SSL
        Boost::capy
        Boost::corosio
        Boost::http
        Threads::Threads
        OpenSSL::Crypto
        SQLite::SQLite3
        utf8proc::utf8proc
        CURL::libcurl_static
        yxml
        lodepng
        simdjson::simdjson
        spdlog::spdlog_header_only
        wslay
)
