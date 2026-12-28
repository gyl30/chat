#ifndef CHAT_SRC_CHANNEL_STORE_HPP
#define CHAT_SRC_CHANNEL_STORE_HPP

#include <cstdint>
#include <expected>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

#include "sqlite_database.hpp"

struct channel_entry
{
    std::int64_t conversation;
    std::string title;
    std::int64_t owner;
    std::int64_t subscriber_count;
    bool subscribed;
    std::string owner_username;
};

struct channel_page
{
    std::vector<channel_entry> channels;
    std::int64_t next = 0;
};

enum class channel_action
{
    kSubscribe,
    kUnsubscribe,
    kDelete
};

enum class channel_rejection
{
    kUnavailable,
    kPermissionDenied
};

struct channel_change
{
    bool changed = false;
    std::vector<std::int64_t> removed;
};

std::expected<channel_page, sqlite_error> list_channels(sqlite_database& db, std::int64_t user, std::string_view query, std::int64_t before);

std::expected<std::int64_t, sqlite_error> create_channel(sqlite_database& db, std::int64_t user, std::string_view title);

std::expected<std::variant<channel_change, channel_rejection>, sqlite_error> change_channel(sqlite_database& db,
                                                                                            std::int64_t user,
                                                                                            std::int64_t channel,
                                                                                            channel_action action);

#endif
