#include <cstdint>
#include <optional>
#include <string>
#include <utility>

#include <simdjson.h>
#include <chat/conversation.hpp>

#include "chat_session.hpp"
#include "member_preference_store.hpp"
#include "timestamp.hpp"
#include "json_codec.hpp"

namespace
{
struct view_params
{
    std::int64_t conversation = 0;
    std::optional<std::int64_t> through;
};

struct notification_params
{
    std::int64_t conversation = 0;
    std::int64_t level = -1;
    std::optional<std::int64_t> until;
};
struct mark_params
{
    std::int64_t conversation = 0;
    std::optional<bool> marked;
};
struct pin_params
{
    std::int64_t conversation = 0;
    std::optional<bool> pinned;
};
}

boost::capy::task<simdjson::error_code> chat_session::handle_conversation_preference(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    std::int64_t conversation = 0, value = 0, until = 0;
    bool const pin = request.method == "set_conversation_pinned";
    bool const notify = request.method == "set_notification_level";
    if (pin)
    {
        pin_params p;
        if (json_codec::read(document, p) || !p.pinned)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        conversation = p.conversation;
        value = *p.pinned;
    }
    else if (notify)
    {
        notification_params p;
        if (json_codec::read(document, p) || p.level < 0 || p.level > 2 ||
            (p.until.value_or(0) != 0 && (p.level != 2 || *p.until <= epoch_milliseconds())))
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        conversation = p.conversation;
        value = p.level;
        until = p.until.value_or(0);
    }
    else
    {
        mark_params p;
        if (json_codec::read(document, p) || !p.marked)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        conversation = p.conversation;
        value = *p.marked;
    }
    if (!document.at_end() || conversation <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto updated = co_await run_db(
        [=, user = *user_id_](sqlite_database& db)
        {
            if (pin)
            {
                return set_conversation_pinned(db, user, conversation, value != 0);
            }
            if (notify)
            {
                return set_notification_level(db, user, conversation, value, until);
            }
            return set_unread_mark(db, user, conversation, value != 0);
        });
    if (!updated || !*updated)
    {
        co_return updated
            ? serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response)
            : serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (notify)
    {
        publish_personal_view({.conversation = conversation, .action = "notifications", .level = value, .until = until});
    }
    else
    {
        publish_personal_view({conversation, "preferences"});
    }
    co_return serialize_json_rpc_success(
        pin ? (value ? R"({"pinned":true})" : R"({"pinned":false})") : R"({"changed":true})", std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_conversation_view(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    view_params params;
    if (json_codec::read(document, params) || !document.at_end() || params.conversation <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    bool const hide = request.method == "hide_conversation";
    if (hide == params.through.has_value() || params.through.value_or(0) < 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto floor = co_await run_db(
        [=, user = *user_id_](sqlite_database& db) -> std::expected<std::int64_t, sqlite_error>
        {
            if (hide)
            {
                return hide_conversation(db, user, params.conversation).transform([](bool changed) { return changed ? 0 : -1; });
            }
            return clear_conversation_history(db, user, params.conversation, *params.through)
                .transform([](std::optional<std::int64_t> through) { return through.value_or(-1); });
        });
    if (!floor || *floor < 0)
    {
        co_return floor
            ? serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response)
            : serialize_json_rpc_server_error(std::move(request.id), response);
    }
    publish_personal_view({params.conversation, hide ? "hide" : "clear", hide ? std::nullopt : std::optional(*floor)});
    co_return serialize_json_rpc_success(
        hide ? R"({"changed":true})" : R"({"through":)" + std::to_string(*floor) + "}", std::move(request.id), response);
}

void chat_session::publish_personal_view(chat::conversation_view_event const& view)
{
    std::string payload;
    if (json_codec::to_string(view).get(payload))
    {
        return;
    }
    auto json = R"({"jsonrpc":"2.0","method":"conversation_view","params":)" + payload + "}";
    publish_to_user(*user_id_, json);
}
