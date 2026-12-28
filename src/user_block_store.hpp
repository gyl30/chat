#ifndef CHAT_SRC_USER_BLOCK_STORE_HPP
#define CHAT_SRC_USER_BLOCK_STORE_HPP

#include <cstdint>
#include <expected>
#include <span>
#include <variant>
#include <vector>

#include <chat/user.hpp>

#include "sqlite_database.hpp"

enum class block_relation
{
    kNone,
    kPeerBlocked,
    kBlockedByPeer
};

enum class block_rejection
{
    kUserNotFound,
    kAccountDeleted
};

struct block_change
{
    chat::user user;
    bool changed = false;
    bool requests_removed = false;
};

std::expected<block_relation, sqlite_error> read_block_relation(sqlite_database& db, std::int64_t actor, std::int64_t peer);
std::expected<block_relation, sqlite_error> read_block_relation(sqlite_database& db, std::int64_t actor, std::span<std::int64_t const> people);

std::expected<std::variant<block_change, block_rejection>, sqlite_error> set_user_block(
    sqlite_database& db, std::int64_t owner, std::int64_t target, bool blocked, std::int64_t now);
std::expected<std::vector<chat::user>, sqlite_error> read_blocked_users(sqlite_database& db, std::int64_t owner);

#endif
