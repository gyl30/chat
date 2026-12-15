#include <functional>
#include <optional>
#include <string>
#include <utility>
#include <vector>
#include <string_view>

#include <simdjson.h>

#include "chat_session.hpp"
#include "friendship_store.hpp"
#include <chat/text.hpp>

boost::capy::task<simdjson::error_code> chat_session::handle_get_contacts(json_rpc_request& request, std::string& response)
{
    auto users = co_await read_db([&, user = *user_id_](sqlite_database& db) { return read_contacts(db, user); });
    if (!users)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_return serialize_json_rpc_success(*users, std::move(request.id), response);
}

namespace
{
struct contact_settings_params
{
    std::optional<std::int64_t> user;
    std::optional<std::string> group;
    std::optional<std::string> name;
    std::optional<std::string> remark;
};

using contact_change = std::function<std::expected<bool, sqlite_error>(sqlite_database&, std::int64_t)>;

std::optional<contact_change> parse_contact_change(std::string_view method, contact_settings_params const& p)
{
    if (p.user && *p.user > 0 && !p.name)
    {
        auto const contact = *p.user;
        if (method == "set_friend_remark" && p.remark && !p.group && chat::valid_label(*p.remark))
        {
            return [contact, remark = *p.remark](sqlite_database& db, std::int64_t owner) { return set_friend_remark(db, owner, contact, remark); };
        }
        if (method == "move_friend" && !p.remark && p.group)
        {
            return [contact, group = *p.group](sqlite_database& db, std::int64_t owner) { return move_friend(db, owner, contact, group); };
        }
    }
    if (p.user || p.remark)
    {
        return std::nullopt;
    }
    if (p.name && !chat::valid_group_name(*p.name, chat::kDefaultFriendGroup))
    {
        return std::nullopt;
    }
    if (method == "create_friend_group" && !p.group && p.name)
    {
        return [name = *p.name](sqlite_database& db, std::int64_t owner) { return create_friend_group(db, owner, name); };
    }
    if (!p.group || p.group->empty())
    {
        return std::nullopt;
    }
    if (method == "rename_friend_group" && p.name)
    {
        return [group = *p.group, name = *p.name](sqlite_database& db, std::int64_t owner) { return rename_friend_group(db, owner, group, name); };
    }
    if (method == "delete_friend_group" && !p.name)
    {
        return [group = *p.group](sqlite_database& db, std::int64_t owner) { return delete_friend_group(db, owner, group); };
    }
    return std::nullopt;
}
}
boost::capy::task<simdjson::error_code> chat_session::handle_contact_settings(json_rpc_request& request, std::string& response)
{
    contact_settings_params p;
    if (!request.params.read(p))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto change = parse_contact_change(request.method, p);
    if (!change)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto result = co_await run_db([&, owner = *user_id_](sqlite_database& db) { return (*change)(db, owner); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*result)
    {
        co_return serialize_json_rpc_error(
            chat::rpc_error::kConversationUnavailable, "Contact or group unavailable", std::move(request.id), response);
    }
    if (std::string json; !json_rpc_notification("contacts_changed", json_rpc_no_params{}).get(json))
    {
        publish_to_user(*user_id_, json);
    }
    co_return serialize_json_rpc_success(R"({"changed":true})", std::move(request.id), response);
}
