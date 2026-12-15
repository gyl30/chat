#ifndef CHAT_SRC_BUNDLE_STORE_HPP
#define CHAT_SRC_BUNDLE_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <span>

#include "sqlite_database.hpp"
#include <chat/message.hpp>

struct bundle_query
{
    std::int64_t conversation = 0, message = 0;
    std::optional<std::int64_t> after;
};

std::expected<bool, sqlite_error> store_bundle(sqlite_database& db, std::int64_t parent, std::int64_t sender, std::span<std::int64_t const> sources);
std::expected<std::optional<chat::forwarded_page>, sqlite_error> read_bundle(sqlite_database& db, std::int64_t user, bundle_query const& query);

#endif
