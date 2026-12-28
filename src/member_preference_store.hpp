#ifndef CHAT_SRC_MEMBER_PREFERENCE_STORE_HPP
#define CHAT_SRC_MEMBER_PREFERENCE_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <vector>

#include "sqlite_database.hpp"

std::expected<bool, sqlite_error> set_conversation_pinned(sqlite_database& db, std::int64_t user, std::int64_t conversation, bool pinned);
std::expected<bool, sqlite_error> set_notification_level(
    sqlite_database& db, std::int64_t user, std::int64_t conversation, std::int64_t level, std::int64_t until);
std::expected<bool, sqlite_error> set_unread_mark(sqlite_database& db, std::int64_t user, std::int64_t conversation, bool marked);
std::expected<bool, sqlite_error> hide_conversation(sqlite_database& db, std::int64_t user, std::int64_t conversation);
std::expected<std::optional<std::int64_t>, sqlite_error> clear_conversation_history(sqlite_database& db,
                                                                                    std::int64_t user,
                                                                                    std::int64_t conversation,
                                                                                    std::int64_t through);
struct read_scope
{
    std::optional<std::int64_t> conversation;
    std::optional<std::int64_t> folder;
};
struct read_target
{
    std::int64_t conversation;
    std::int64_t tail;
    bool advanced;
    bool personal;
};

std::expected<std::vector<read_target>, sqlite_error> mark_listed_read(sqlite_database& db, std::int64_t user, read_scope const& scope);

#endif
