#ifndef CHAT_SRC_PUBLISH_STORE_HPP
#define CHAT_SRC_PUBLISH_STORE_HPP
#include <variant>

#include <optional>
#include <string>
#include <vector>
#include "message_payload.hpp"
#include "conversation_store.hpp"
#include "upload_store.hpp"

struct publish_key_info
{
    std::int64_t key_id;
    std::string name;
    std::int64_t created_at, last_used_at;
};

struct publish_key_list
{
    std::vector<publish_key_info> keys;
};

struct publish_key_created
{
    std::int64_t key_id;
    std::string name, token;
    std::int64_t created_at;
};

using key_result = std::variant<publish_key_list, publish_key_created, bool, std::monostate>;
std::expected<key_result, sqlite_error> manage_publish_keys(sqlite_database& db, std::int64_t user, std::int64_t channel,
                                                            std::string const& name, std::int64_t revoke);

enum class publish_target
{
    kChannel,
    kMessage,
    kPhoto,
    kDocument,
    kEdit,
    kTyping,
    kAgentState
};

struct channel_post
{
    publish_target target = publish_target::kChannel;
    std::int64_t edit_id = 0;
    std::optional<bool> edit_markdown;
    std::optional<bool> typing;
    std::int64_t conversation = 0, sender = 0, key_id = 0, client_id = 0;
    std::string digest, request_id, fingerprint, text;
    std::optional<std::int64_t> reply_to;
    std::optional<std::string> caption;
    bool markdown = false;
    upload_description file;
};

struct post_result
{
    int status = 0;
    std::int64_t id = 0;
    message_broadcast notification{};
    conversation_audience audience{};
};

using post_outcome = std::expected<post_result, sqlite_error>;
post_outcome save_agent_state(sqlite_database& db, channel_post const& post);
post_outcome check_publication(sqlite_database& db, channel_post& post);
post_outcome save_publication(sqlite_database& db, channel_post& post, multipart_upload const* upload);
#endif
