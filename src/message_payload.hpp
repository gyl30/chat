#ifndef CHAT_SRC_MESSAGE_PAYLOAD_HPP
#define CHAT_SRC_MESSAGE_PAYLOAD_HPP

#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <chat/message.hpp>
#include <simdjson.h>

#include "json_codec.hpp"
#include "json_rpc.hpp"
#include "message_history.hpp"

struct message_payload
{
    std::string nickname{};
    std::int64_t forwarded_user = 0;
    std::string forwarded_from{};
    std::int64_t id = 0;
    std::int64_t revision = 0;
    std::int64_t conversation = 0;
    std::int64_t from = 0;
    std::string username;
    std::int64_t timestamp = 0;
    std::string text;
    std::optional<chat::quoted_message> reply;
    std::optional<std::int64_t> edited_at;
    bool deleted = false;
    std::string content;
    std::optional<chat::poll_summary> poll;
    bool markdown = false;
    bool mention_all = false;
    std::optional<chat::attachment_info> attachment;
    std::optional<std::string> caption;
    std::int64_t avatar_revision = 0;
    bool has_avatar = false;
    std::int64_t reaction_revision = 0;
    std::vector<chat::reaction> reactions;
    std::vector<chat::mention> mentions;
    std::optional<std::int64_t> client_id;
};

inline message_payload make_message_payload(stored_message const& message, bool include_client_id = false)
{
    message_payload value;
    value.forwarded_user = message.forwarded_user;
    value.forwarded_from = message.forwarded_from;
    value.id = message.id;
    value.revision = message.revision;
    value.conversation = message.conversation;
    value.from = message.from;
    value.username = message.username;
    value.nickname = message.nickname;
    value.timestamp = message.timestamp;
    value.text = message.text;
    value.poll = message.poll;
    value.content = message.content;
    value.markdown = message.markdown;
    value.mention_all = message.mention_all;
    value.reply = message.reply;
    value.edited_at = message.edited_at;
    value.deleted = message.deleted;
    value.attachment = message.attachment;
    if (!message.caption.empty())
    {
        value.caption = message.caption;
    }
    value.avatar_revision = message.avatar.revision;
    value.has_avatar = message.avatar.present;
    value.reaction_revision = message.reaction_revision;
    value.reactions = message.reactions;
    value.mentions = message.mentions;
    if (include_client_id)
    {
        value.client_id = message.client_id;
    }
    return value;
}

struct quoted_notification
{
    std::int64_t id{};
    std::string without_quote;
};

struct message_broadcast
{
    std::string json;
    std::int64_t id{};
    quoted_notification quote;

    simdjson::error_code serialize(std::string_view method, message_payload value)
    {
        id = value.id;
        value.client_id.reset();
        if (auto error = json_rpc_notification(method, value).get(json))
        {
            return error;
        }
        if (value.reply)
        {
            quote.id = value.reply->id;
            value.reply.reset();
            return json_rpc_notification(method, value).get(quote.without_quote);
        }
        return simdjson::SUCCESS;
    }
};

#endif
