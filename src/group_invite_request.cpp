#include <algorithm>
#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>

#include <openssl/rand.h>
#include <simdjson.h>

#include <chat/invite.hpp>

#include "chat_session.hpp"
#include "invite_attempts.hpp"
#include "database.hpp"
#include "group_access_store.hpp"
#include "json_codec.hpp"

boost::capy::task<simdjson::error_code> chat_session::handle_group_invite(json_rpc_request& request, std::string& response)
{
    auto const joining = request.method == "join_group";
    auto const creating = request.method == "create_group_invite";
    auto const revoking = request.method == "revoke_group_invite";
    std::int64_t conversation = 0;
    std::string token;
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (request.method == "group_governance")
    {
        chat::group_management params;
        if (json_codec::read(document, params) || !document.at_end() || params.conversation <= 0)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        auto const actor = *user_id_;
        auto changed = co_await run_db([&](sqlite_database& db) { return manage_group(db, actor, params); });
        if (!changed)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (auto const* rejected = std::get_if<group_member_rejection>(&*changed))
        {
            if (*rejected == group_member_rejection::kInvalidTarget)
            {
                co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
            }
            bool const unavailable = *rejected == group_member_rejection::kUnavailable;
            co_return serialize_json_rpc_error(unavailable ? chat::rpc_error::kConversationUnavailable : chat::rpc_error::kPermissionDenied,
                                               unavailable ? "Group unavailable" : "Group permission denied", std::move(request.id), response);
        }
        auto const& result = std::get<chat::group_governance>(*changed);
        if (params.action == "ban" && result.changed)
        {
            publish_conversation_removed(params.conversation, std::span(&params.user, 1));
            co_await publish_conversation_changed(params.conversation);
        }
        co_return serialize_json_rpc_value(result, std::move(request.id), response);
    }
    simdjson::error_code parse_error;
    if (joining)
    {
        struct join_group_params
        {
            std::string token;
        };
        join_group_params params;
        parse_error = json_codec::read(document, params);
        token = std::move(params.token);
    }
    else
    {
        struct group_invite_params
        {
            std::int64_t conversation = 0;
        };
        group_invite_params params;
        parse_error = json_codec::read(document, params);
        conversation = params.conversation;
    }
    if (parse_error || !document.at_end() || (!joining && conversation <= 0) || (joining && !chat::valid_invite_token(token)))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (joining && invite_attempts_.blocked(*user_id_))
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kTooManyInviteAttempts, "Too many invite attempts", std::move(request.id), response);
    }
    auto const user = *user_id_;
    if (joining)
    {
        auto joined = co_await run_db([&](sqlite_database& db) { return join_with_invite(db, user, token); });
        if (!joined)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!*joined)
        {
            invite_attempts_.record_failure(user);
            co_return serialize_json_rpc_error(chat::rpc_error::kInviteUnavailable, "Invite unavailable", std::move(request.id), response);
        }
        auto& group = **joined;
        bool const pending = group.result.state == chat::group_join_state::kPending;
        bool const added = group.result.state == chat::group_join_state::kJoined;
        if (group.request_changed)
        {
            co_await publish_join_request(group.result.conversation, user, pending ? "pending" : "accepted");
        }
        if (added)
        {
            co_await publish_conversation_changed(group.result.conversation);
        }
        struct result
        {
            std::int64_t conversation;
            std::string title;
            std::uint64_t member_count;
            std::string_view state;
        };
        co_return serialize_json_rpc_value(result{group.result.conversation,
                                                  std::move(group.result.title),
                                                  group.result.member_count,
                                                  pending ? "pending"
                                                  : added ? "joined"
                                                          : "member"},
                                           std::move(request.id),
                                           response);
    }
    auto const action = creating ? invite_action::kCreate : revoking ? invite_action::kRevoke : invite_action::kInspect;
    auto changed = co_await run_db([=](sqlite_database& db) { return change_group_invite(db, conversation, user, action); });
    if (!changed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<group_member_rejection>(&*changed))
    {
        bool const unavailable = *rejected == group_member_rejection::kUnavailable;
        co_return serialize_json_rpc_error(unavailable ? chat::rpc_error::kConversationUnavailable : chat::rpc_error::kPermissionDenied,
                                           unavailable ? "Group unavailable" : "Group permission denied",
                                           std::move(request.id),
                                           response);
    }
    auto& invite = std::get<group_invite_change>(*changed);
    if (invite.changed)
    {
        co_await publish_conversation_changed(conversation);
    }
    struct result
    {
        std::optional<std::string> token;
    };
    co_return serialize_json_rpc_value(result{std::move(invite.token)}, std::move(request.id), response);
}
