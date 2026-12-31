#include <chat/text.hpp>

#include "bot_store.hpp"
#include "chat_session.hpp"

namespace
{
bool normalize_name(std::string& name)
{
    auto current = name.begin();
    auto first = name.end(), last = name.end();
    while (current != name.end())
    {
        auto start = current;
        auto value = boost::locale::utf::utf_traits<char>::decode(current, name.end());
        if (chat::unicode_whitespace(value))
            continue;
        if (first == name.end())
            first = start;
        last = current;
    }
    name = std::string(first, last);
    if (!chat::valid_group_name(name, ""))
        return false;
    current = name.begin();
    while (current != name.end())
    {
        auto value = boost::locale::utf::utf_traits<char>::decode(current, name.end());
        if (value < 32 || (value >= 127 && value <= 159))
            return false;
    }
    return true;
}
}

boost::capy::task<simdjson::error_code> chat_session::handle_bots(json_rpc_request& request, std::string& response)
{
    if (request.method == "list_bots")
    {
        struct empty_params {} params;
        if (request.params.present && !request.params.read(params))
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        auto bots = co_await read_db([owner = *user_id_](sqlite_database& db) { return list_bots(db, owner); });
        if (!bots)
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        co_return serialize_json_rpc_field("bots", *bots, std::move(request.id), response);
    }

    struct target
    {
        std::int64_t bot_id;
    } params{};
    bot_options options;
    auto const creating = request.method == "create_bot";
    auto const revoking = request.method == "revoke_bot_token";
    if (creating)
    {
        if (!request.params.read(options) || !normalize_name(options.name) || !chat::valid_nickname(options.description) ||
            chat::code_point_count(options.description) > 128)
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    else if (!request.params.read(params) || params.bot_id <= 0)
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);

    auto result = co_await run_db([&, owner = *user_id_](sqlite_database& db)
    {
        return creating ? manage_bot(db, owner, options) : manage_bot(db, owner, params.bot_id, revoking);
    });
    if (!result)
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    if (auto const* issued = std::get_if<issued_bot>(&*result))
    {
        if (creating)
            co_await publish_conversation_changed(issued->bot.conversation);
        co_return serialize_json_rpc_value(*issued, std::move(request.id), response);
    }
    if (auto const* changed = std::get_if<bool>(&*result))
        co_return serialize_json_rpc_field("changed", *changed, std::move(request.id), response);
    co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Bot permission denied", std::move(request.id), response);
}
