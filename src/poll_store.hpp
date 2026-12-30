#ifndef CHAT_SRC_POLL_STORE_HPP
#define CHAT_SRC_POLL_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <utility>
#include <variant>
#include <vector>

#include "sqlite_database.hpp"
#include <chat/message.hpp>

struct poll_query
{
    std::int64_t conversation = 0, message = 0;
    std::optional<std::int64_t> choice, after, choices;
};

enum class poll_operation
{
    kRead,
    kVote,
    kClose,
    kListVoters,
};

enum class poll_rejection
{
    kUnavailable,
    kForbidden,
    kClosed,
    kBadChoice
};

struct poll_change
{
    chat::poll_state state;
    std::int64_t revision = 0;
    bool changed = false;
    std::vector<std::pair<std::int64_t, std::int64_t>> recipients;
};

using poll_outcome = std::variant<poll_change, chat::poll_voters, poll_rejection>;

std::expected<poll_outcome, sqlite_error> access_poll(sqlite_database& db, std::int64_t user, poll_query const& query, poll_operation operation);
std::expected<chat::poll_summary, sqlite_error> read_poll_summary(sqlite_database& db, std::int64_t message, std::int64_t viewer);
void project_ballot(chat::poll_summary& summary, std::int64_t selection);

#endif
