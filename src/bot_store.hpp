#ifndef CHAT_SRC_BOT_STORE_HPP
#define CHAT_SRC_BOT_STORE_HPP

#include <chat/conversation.hpp>
#include <cstdint>
#include <optional>
#include <string>
#include <variant>
#include <vector>

#include "sqlite_database.hpp"

struct bot_info
{
    std::int64_t id, conversation;
    std::string name, description;
    bool can_receive, can_upload, active;
};

struct bot_options
{
    static constexpr std::string_view kDefaultedFields[] = {"description", "can_receive", "can_upload"};
    std::string name, description;
    bool can_receive = true, can_upload = true;
};

struct bot_binding_options
{
    std::int64_t bot_id, conversation;
    std::string alias;
    bool can_receive, can_send, can_upload;
};

struct unbind_bot
{
    std::int64_t bot_id, conversation;
};

struct delete_bot {};
using bot_edit = std::variant<bot_options, delete_bot, bot_binding_options, unbind_bot>;
struct bot_edit_result
{
    bool changed;
    std::vector<std::int64_t> conversations;
};

std::expected<bool, sqlite_error> owns_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot);
std::expected<std::optional<chat::bot_bindings>, sqlite_error> list_bot_bindings(sqlite_database& db, std::int64_t owner, std::int64_t bot);
std::expected<std::optional<bot_edit_result>, sqlite_error> edit_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot, bot_edit const& change);

struct issued_bot
{
    bot_info bot;
    std::string token;
};

using bot_change = std::variant<issued_bot, bool, std::monostate>;

std::expected<std::vector<bot_info>, sqlite_error> list_bots(sqlite_database& db, std::int64_t owner);
std::expected<bot_change, sqlite_error> manage_bot(sqlite_database& db, std::int64_t owner, bot_options const& options);
std::expected<bot_change, sqlite_error> manage_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot, bool revoke);

struct bot_identity
{
    bot_info bot;
    std::int64_t owner, key_id;
    std::string username;
};

std::expected<std::optional<bot_identity>, sqlite_error> lookup_bot(sqlite_database& db, std::string_view digest);

struct bot_query
{
    std::optional<std::int64_t> offset;
    bool extended = false, file = false;
};

struct bot_file
{
    std::string key;
    std::int64_t size;
    std::string checksum;
};

struct bot_updates
{
    std::string items;
};

std::expected<std::vector<chat::agent_entry>, sqlite_error> agent_inbox(sqlite_database& db, std::int64_t owner);

struct bot_capability
{
    std::int64_t conversation;
    std::string title;
    bool channel;
    std::string alias;
    bool can_receive, can_send, can_upload;
};

struct bot_profile
{
    bool ok;
    bot_info bot;
    std::vector<bot_capability> targets;
    std::int64_t last_seen;
    bool online;
};

using bot_query_result = std::variant<bot_profile, bot_updates, bot_file, int>;
std::expected<bot_query_result, sqlite_error> read_bot(sqlite_database& db, std::string_view digest, bot_query const& query);

#endif
