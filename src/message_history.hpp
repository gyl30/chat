#ifndef CHAT_SRC_MESSAGE_HISTORY_HPP
#define CHAT_SRC_MESSAGE_HISTORY_HPP

#include <cstddef>
#include <cstdint>
#include <expected>
#include <optional>

#include <chat/message.hpp>

#include "sqlite_database.hpp"

inline constexpr std::size_t kMessageHistoryPageSize = 50;

std::expected<std::optional<chat::messages_result>, sqlite_error> read_message_history(sqlite_database& db,
                                                                                       std::int64_t user,
                                                                                       std::int64_t conversation,
                                                                                       std::optional<std::int64_t> before,
                                                                                       std::optional<std::int64_t> after,
                                                                                       std::string_view search = "",
                                                                                       std::optional<std::int64_t> around = {},
                                                                                       std::optional<chat::message_category> category = {},
                                                                                       bool capture_unread = false,
                                                                                       std::size_t limit = kMessageHistoryPageSize);

std::expected<chat::message_search_page, sqlite_error> search_all_messages(sqlite_database& db,
                                                                           std::int64_t user,
                                                                           chat::message_search_filter const& filter,
                                                                           std::optional<std::int64_t> before);

std::expected<std::vector<chat::message_search_scope>, sqlite_error> read_message_search_scopes(sqlite_database& db, std::int64_t user);

std::expected<std::optional<chat::message>, sqlite_error> read_message(sqlite_database& db,
                                                                       std::int64_t user,
                                                                       std::int64_t conversation,
                                                                       std::int64_t message);

std::expected<std::optional<bool>, sqlite_error> set_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message, bool bookmarked);
std::expected<bool, sqlite_error> has_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message);
std::expected<chat::bookmark_page, sqlite_error> read_message_bookmarks(sqlite_database& db,
                                                                        std::int64_t user,
                                                                        std::string_view query,
                                                                        std::optional<std::int64_t> before);

struct read_position_change
{
    std::int64_t message;
    bool advanced;
    bool personal;
};

std::expected<std::optional<read_position_change>, sqlite_error> update_read_position(sqlite_database& db,
                                                                                      std::int64_t user,
                                                                                      std::int64_t conversation,
                                                                                      std::int64_t message);

#endif
