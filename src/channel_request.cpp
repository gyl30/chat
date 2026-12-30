#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <variant>

#include <chat/text.hpp>

#include "channel_store.hpp"
#include "publish_store.hpp"
#include "chat_session.hpp"

namespace
{
struct list_channels_params
{
    static constexpr std::string_view kDefaultedFields[] = {"query"};
    std::string query;
    std::optional<std::int64_t> before;
};
}

boost::capy::task<simdjson::error_code> chat_session::handle_create_channel(json_rpc_request& request, std::string& response)
{
    struct create_params
    {
        std::string title;
    };
    create_params params;
    if (!request.params.read(params) || !chat::valid_group_title(params.title))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto created = co_await run_db([&, user = *user_id_](sqlite_database& db) { return create_channel(db, user, params.title); });
    if (!created)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_await publish_conversation_changed(*created);
    co_return serialize_json_rpc_field("conversation", *created, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_list_channels(json_rpc_request& request, std::string& response)
{
    list_channels_params params;
    if ((request.params.present && !request.params.read(params)) || params.before.value_or(1) <= 0 || params.query.size() > 256 ||
        params.query.contains('\0'))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto page =
        co_await read_db([&, user = *user_id_](sqlite_database& db) { return list_channels(db, user, params.query, params.before.value_or(0)); });
    if (!page)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_return serialize_json_rpc_value(*page, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_change_channel(json_rpc_request& request, std::string& response)
{
    struct change_params
    {
        std::int64_t conversation = 0;
    };
    change_params params;
    if (!request.params.read(params) || params.conversation <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto const action = request.method == "delete_channel"      ? channel_action::kDelete
                        : request.method == "subscribe_channel" ? channel_action::kSubscribe
                                                                : channel_action::kUnsubscribe;
    auto result = co_await run_db([=, user = *user_id_](sqlite_database& db) { return change_channel(db, user, params.conversation, action); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<channel_rejection>(&*result))
    {
        if (*rejected == channel_rejection::kPermissionDenied)
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Channel permission denied", std::move(request.id), response);
        }
        co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Channel unavailable", std::move(request.id), response);
    }
    auto const& change = std::get<channel_change>(*result);
    publish_conversation_removed(params.conversation, change.removed);
    if (change.changed && action != channel_action::kDelete)
    {
        co_await publish_conversation_changed(params.conversation);
    }
    co_return serialize_json_rpc_field("changed", change.changed, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_publish_keys(json_rpc_request& request, std::string& response)
{
    struct key_params
    {
        std::int64_t conversation;
        std::optional<std::string> name;
        std::optional<std::int64_t> key_id;
    };
    key_params p{};
    if (!request.params.read(p) || p.conversation <= 0 || (request.method == "create_publish_key") != p.name.has_value() ||
        (request.method == "revoke_publish_key") != p.key_id.has_value() || p.key_id.value_or(1) <= 0 ||
        (p.name && (p.name->size() > 128 || !chat::valid_short_text(*p.name, 128) || chat::has_directional_control(*p.name) ||
                    std::ranges::any_of(*p.name, [](unsigned char c) { return c < 32 || c == 127; }))))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto result = co_await run_db([&, user = *user_id_](sqlite_database& db) {
        return manage_publish_keys(db, user, p.conversation, p.name.value_or(""), p.key_id.value_or(0));
    });
    if (!result)
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    if (auto const* list = std::get_if<publish_key_list>(&*result))
        co_return serialize_json_rpc_value(*list, std::move(request.id), response);
    if (auto const* created = std::get_if<publish_key_created>(&*result))
        co_return serialize_json_rpc_value(*created, std::move(request.id), response);
    if (auto const* changed = std::get_if<bool>(&*result))
        co_return serialize_json_rpc_field("changed", *changed, std::move(request.id), response);
    co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Channel permission denied", std::move(request.id), response);
}
