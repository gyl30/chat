#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include <simdjson.h>

#include "chat_session.hpp"
#include "database.hpp"
#include "friendship_store.hpp"
#include "send_refusal.hpp"
#include "user_payload.hpp"

namespace
{
struct contact_params
{
    std::int64_t user = 0;
};
struct respond_params
{
    std::int64_t user = 0;
    bool accept = false;
};

send_refusal friendship_refusal(friendship_rejection rejection)
{
    switch (rejection)
    {
        case friendship_rejection::kUserNotFound:
            break;
        case friendship_rejection::kAlreadyFriends:
            return {chat::rpc_error::kFriendshipRejected, "Already friends"};
        case friendship_rejection::kNoIncomingRequest:
            return {chat::rpc_error::kFriendshipRejected, "Incoming friend request not found"};
        case friendship_rejection::kPeerBlocked:
            return kPeerBlockedRefusal;
        case friendship_rejection::kBlockedByPeer:
            return kBlockedByPeerRefusal;
        case friendship_rejection::kAccountDeleted:
            return kAccountDeletedRefusal;
    }
    return {chat::rpc_error::kFriendshipRejected, "User not found"};
}

}

boost::capy::task<simdjson::error_code> chat_session::handle_contact_change(json_rpc_request& request, std::string& response)
{
    contact_params params;
    respond_params answer;
    bool parsed = request.method == "respond_friend_request" ? request.params.read(answer) : request.params.read(params);
    if (request.method == "respond_friend_request")
    {
        params.user = answer.user;
    }
    if (!parsed || params.user <= 0 || params.user == *user_id_)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto action = friendship_action::kRemove;
    if (request.method == "send_friend_request")
    {
        action = friendship_action::kRequest;
    }
    else if (request.method == "respond_friend_request")
    {
        action = answer.accept ? friendship_action::kAccept : friendship_action::kReject;
    }
    auto result = co_await run_db([=, user = *user_id_](sqlite_database& db) { return change_friendship(db, user, params.user, action); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejection = std::get_if<friendship_rejection>(&*result))
    {
        auto const refusal = friendship_refusal(*rejection);
        co_return serialize_json_rpc_error(refusal.code, refusal.message, std::move(request.id), response);
    }
    auto const& change = std::get<friendship_change>(*result);
    if (change.previous != change.result.state)
    {
        if (std::string json; !json_rpc_notification("friendship", json_rpc_no_params{}).get(json))
        {
            for (auto recipient : {*user_id_, params.user})
            {
                publish_to_user(recipient, json);
            }
        }
    }
    if (action == friendship_action::kRemove)
    {
        co_return serialize_json_rpc_field("removed", change.previous == chat::friendship_state::kAccepted, std::move(request.id), response);
    }
    struct payload
    {
        user_payload user;
        std::string_view state;
    };
    std::string_view state;
    switch (change.result.state)
    {
        case chat::friendship_state::kAccepted:
            state = "accepted";
            break;
        case chat::friendship_state::kIncomingPending:
            state = "incoming_pending";
            break;
        case chat::friendship_state::kOutgoingPending:
            state = "outgoing_pending";
            break;
        case chat::friendship_state::kNone:
            state = "none";
            break;
    }
    co_return serialize_json_rpc_value(payload{make_user_payload(change.result.user), state}, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_get_friend_requests(json_rpc_request& request, std::string& response)
{
    auto requests = co_await read_db([user = *user_id_](sqlite_database& db) { return read_friend_requests(db, user); });
    if (!requests)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    struct item
    {
        user_payload user;
        std::int64_t created_at;
    };
    struct result
    {
        std::vector<item> incoming, outgoing;
    };
    result value;
    for (auto const& request : requests->incoming)
    {
        value.incoming.push_back({make_user_payload(request.user), request.created_at});
    }
    for (auto const& request : requests->outgoing)
    {
        value.outgoing.push_back({make_user_payload(request.user), request.created_at});
    }
    co_return serialize_json_rpc_value(value, std::move(request.id), response);
}
