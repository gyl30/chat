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
    if (request.method == "list_bots" || request.method == "agent_inbox")
    {
        struct empty_params {} params;
        if (request.params.present && !request.params.read(params))
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        if (request.method == "agent_inbox")
        {
            auto entries = co_await read_db([owner = *user_id_](sqlite_database& db) { return agent_inbox(db, owner); });
            if (!entries)
                co_return serialize_json_rpc_server_error(std::move(request.id), response);
            co_return serialize_json_rpc_field("entries", *entries, std::move(request.id), response);
        }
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
    std::optional<bot_edit> edit;
    auto const creating = request.method == "create_bot";
    auto const revoking = request.method == "revoke_bot_token";
    if (creating || request.method == "update_bot")
    {
        if (creating)
        {
            if (!request.params.read(options))
                co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        else
        {
            struct profile
            {
                std::int64_t bot_id;
                std::string name, description;
                bool can_receive, can_upload;
            } update{};
            if (!request.params.read(update) || update.bot_id <= 0)
                co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
            params.bot_id = update.bot_id;
            options = {std::move(update.name), std::move(update.description), update.can_receive, update.can_upload};
        }
        if (!normalize_name(options.name) || !chat::valid_nickname(options.description) ||
            chat::code_point_count(options.description) > 128)
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        if (!creating)
            edit = std::move(options);
    }
    else if (request.method == "set_bot_binding")
    {
        bot_binding_options binding{};
        if (!request.params.read(binding) || binding.bot_id <= 0 || binding.conversation <= 0 || binding.alias.empty() ||
            binding.alias.size()>32 || binding.alias.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_") != std::string::npos)
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        params.bot_id = binding.bot_id;
        edit = std::move(binding);
    }
    else if (request.method == "remove_bot_binding")
    {
        unbind_bot remove{};
        if (!request.params.read(remove) || remove.bot_id <= 0 || remove.conversation <= 0)
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        params.bot_id = remove.bot_id;
        edit = remove;
    }
    else if (!request.params.read(params) || params.bot_id <= 0)
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    else if (request.method == "delete_bot")
        edit = delete_bot{};
    else if (request.method == "list_bot_bindings")
    {
        auto bindings = co_await read_db([&, owner = *user_id_](sqlite_database& db){return list_bot_bindings(db,owner,params.bot_id);});
        if (!bindings)
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        if (!*bindings)
            co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Bot permission denied", std::move(request.id), response);
        co_return serialize_json_rpc_value(**bindings, std::move(request.id), response);
    }

    if (edit)
    {
        auto result = co_await run_db([&, owner = *user_id_](sqlite_database& db){return edit_bot(db,owner,params.bot_id,*edit);});
        if (!result)
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        if (!*result)
            co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Bot permission denied", std::move(request.id), response);
        for (auto room : (**result).conversations)
            co_await publish_conversation_changed(room);
        co_return serialize_json_rpc_field("changed", (**result).changed, std::move(request.id), response);
    }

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
