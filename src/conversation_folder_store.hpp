#ifndef CHAT_SRC_CONVERSATION_FOLDER_STORE_HPP
#define CHAT_SRC_CONVERSATION_FOLDER_STORE_HPP

#include <cstdint>
#include <expected>
#include <string_view>

#include "sqlite_database.hpp"

std::expected<bool, sqlite_error> create_conversation_folder(sqlite_database& db, std::int64_t user, std::string_view name);
std::expected<bool, sqlite_error> rename_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, std::string_view name);
std::expected<bool, sqlite_error> delete_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder);
std::expected<bool, sqlite_error> reorder_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, bool up);
std::expected<bool, sqlite_error> move_conversation_to_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, std::int64_t conversation);

#endif
