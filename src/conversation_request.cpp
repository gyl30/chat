#include <algorithm>
#include <cstdint>
#include <string>
#include <utility>
#include <vector>

#include <simdjson.h>
#include <chat/text.hpp>

#include "chat_session.hpp"
#include "database.hpp"
#include "conversation_store.hpp"
#include "send_refusal.hpp"
#include "user_payload.hpp"

namespace
{

struct create_conversation_params
{
    static constexpr std::string_view kDefaultedFields[] = {"user", "title", "members"};
    std::int64_t user = 0;
    std::string title;
    std::vector<std::int64_t> members;
};

send_refusal group_creation_refusal(group_member_rejection rejection)
{
    if (rejection == group_member_rejection::kPeerBlocked)
    {
        return kPeerBlockedRefusal;
    }
    if (rejection == group_member_rejection::kBlockedByPeer)
    {
        return kBlockedByPeerRefusal;
    }
    if (rejection == group_member_rejection::kAccountDeleted)
    {
        return kAccountDeletedRefusal;
    }
    return {chat::rpc_error::kUserUnavailable, "User unavailable"};
}

}

boost::capy::task<simdjson::error_code> chat_session::handle_create_conversation(json_rpc_request& request, std::string& response)
{
    create_conversation_params params;
    if (!request.params.read(params))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto const group = request.method == "create_group";
    std::sort(params.members.begin(), params.members.end());
    if ((!group && (params.user <= 0 || !params.title.empty() || !params.members.empty())) ||
        (group && (params.user != 0 || !chat::valid_group_title(params.title) || params.members.empty() || params.members.front() <= 0 ||
                   std::adjacent_find(params.members.begin(), params.members.end()) != params.members.end() ||
                   std::binary_search(params.members.begin(), params.members.end(), *user_id_))))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (!group)
    {
        auto direct = co_await run_db([&, user = *user_id_](sqlite_database& db) { return open_direct(db, user, params.user); });
        if (!direct)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (auto const* rejected = std::get_if<direct_rejection>(&*direct))
        {
            auto const refusal = *rejected == direct_rejection::kAccountDeleted ? kAccountDeletedRefusal
                                                                                : send_refusal{chat::rpc_error::kUserUnavailable, "Contact required"};
            co_return serialize_json_rpc_error(refusal.code, refusal.message, std::move(request.id), response);
        }
        co_return serialize_json_rpc_field("conversation", std::get<std::int64_t>(*direct), std::move(request.id), response);
    }
    auto created = co_await run_db([&, user = *user_id_](sqlite_database& db) { return create_group(db, user, params.title, params.members); });
    if (!created)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<group_member_rejection>(&*created))
    {
        auto const refusal = group_creation_refusal(*rejected);
        co_return serialize_json_rpc_error(refusal.code, refusal.message, std::move(request.id), response);
    }
    auto const id = std::get<std::int64_t>(*created);
    co_await publish_conversation_changed(id);
    co_return serialize_json_rpc_field("conversation", id, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_get_members(json_rpc_request& request, std::string& response)
{
    struct params_type
    {
        std::int64_t conversation = 0;
    };
    params_type params;
    if (!request.params.read(params) || params.conversation <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto members = co_await read_db([=, user = *user_id_](sqlite_database& db) { return read_conversation_members(db, params.conversation, user); });
    if (!members)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (members->empty())
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response);
    }
    struct member_payload
    {
        std::int64_t id;
        std::string username;
        std::int64_t avatar_revision;
        bool has_avatar;
        std::string_view role;
        std::int64_t speech_until;
        std::string nickname, remark;
        std::int64_t joined_message_id;
    };
    struct result
    {
        std::vector<member_payload> members;
    };
    result value;
    value.members.reserve(members->size());
    for (auto& member : *members)
    {
        auto role = member.role == chat::member_role::kOwner ? "owner" : member.role == chat::member_role::kAdmin ? "admin" : "member";
        value.members.push_back({member.id,
                                 std::move(member.username),
                                 member.avatar.revision,
                                 member.avatar.present,
                                 role,
                                 member.speech_until,
                                 std::move(member.nickname),
                                 std::move(member.remark),
                                 member.joined_message_id});
    }
    co_return serialize_json_rpc_value(value, std::move(request.id), response);
}
