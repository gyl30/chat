#include <cstdint>
#include <string>
#include <utility>
#include <variant>
#include <vector>

#include <simdjson.h>
#include <chat/error.hpp>

#include "chat_session.hpp"
#include "json_codec.hpp"
#include "send_refusal.hpp"
#include "timestamp.hpp"
#include "user_block_store.hpp"
#include "user_payload.hpp"

namespace
{

struct block_params
{
    std::int64_t user = 0;
};

struct blocked_users
{
    std::vector<user_payload> users;
};

struct block_notification
{
    user_payload user;
    bool blocked;
};

}

boost::capy::task<simdjson::error_code> chat_session::handle_user_blocks(json_rpc_request& request, std::string& response)
{
    auto const user = *user_id_;
    if (request.method == "list_blocked_users")
    {
        auto users = co_await read_db([user](sqlite_database& db) { return read_blocked_users(db, user); });
        if (!users)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        blocked_users payload;
        payload.users.reserve(users->size());
        for (auto const& item : *users)
        {
            payload.users.push_back(make_user_payload(item));
        }
        co_return serialize_json_rpc_value(payload, std::move(request.id), response);
    }

    block_params params;
    if (!request.params.read(params) || params.user <= 0 || params.user == user)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto const blocking = request.method == "block_user";
    auto change = co_await run_db([&](sqlite_database& db) { return set_user_block(db, user, params.user, blocking, epoch_milliseconds()); });
    if (!change)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejection = std::get_if<block_rejection>(&*change))
    {
        auto const refusal = *rejection == block_rejection::kAccountDeleted ? kAccountDeletedRefusal
                                                                            : send_refusal{chat::rpc_error::kUserUnavailable, "User not found"};
        co_return serialize_json_rpc_error(refusal.code, refusal.message, std::move(request.id), response);
    }
    auto const& result = std::get<block_change>(*change);
    if (result.changed)
    {
        if (std::string json; !json_rpc_notification("blocks_changed", block_notification{make_user_payload(result.user), blocking}).get(json))
        {
            publish_to_user(user, json);
        }
    }
    if (result.requests_removed)
    {
        if (std::string json; !json_rpc_notification("friendship", json_rpc_no_params{}).get(json))
        {
            for (auto recipient : {user, params.user})
            {
                publish_to_user(recipient, json);
            }
        }
    }
    co_return serialize_json_rpc_field("changed", result.changed, std::move(request.id), response);
}
