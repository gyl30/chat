#include <cstdint>
#include <string>
#include <utility>
#include <vector>

#include <simdjson.h>

#include "chat_session.hpp"
#include "member_preference_store.hpp"
#include "message_history.hpp"
#include <chat/conversation.hpp>

namespace
{

struct mark_read_params
{
    std::int64_t conversation = 0;
    std::int64_t message = 0;
};

}

boost::capy::task<simdjson::error_code> chat_session::handle_mark_read(json_rpc_request& request, std::string& response)
{
    mark_read_params params{};
    if (!request.params.read(params) || params.conversation <= 0 || params.message <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }

    auto position =
        co_await run_db([=, user = *user_id_](sqlite_database& db) { return update_read_position(db, user, params.conversation, params.message); });
    if (!position || !*position)
    {
        co_return position ? serialize_json_rpc_invalid_params(std::move(request.id), response)
                           : serialize_json_rpc_server_error(std::move(request.id), response);
    }

    if ((*position)->advanced)
    {
        co_await publish_read(params.conversation, (*position)->message, (*position)->personal);
    }

    struct read_result
    {
        std::int64_t message;
    };
    co_return serialize_json_rpc_value(read_result{(*position)->message}, std::move(request.id), response);
}

boost::capy::task<> chat_session::publish_read(std::int64_t conversation, std::int64_t message, bool personal)
{
    struct read_event
    {
        std::int64_t conversation = 0, user = 0, message = 0;
    };
    if (std::string json; !json_rpc_notification("read", read_event{conversation, *user_id_, message}).get(json))
    {
        if (personal)
        {
            for (auto* session : users_.sessions(*user_id_))
            {
                if (session != this)
                {
                    session->enqueue_message(json, conversation, message);
                }
            }
            co_return;
        }
        co_await publish_conversation(conversation, std::move(json), false, message);
    }
}

boost::capy::task<simdjson::error_code> chat_session::handle_bulk_read(json_rpc_request& request, std::string& response)
{
    read_scope scope;
    if (!request.params.read(scope) || (scope.conversation && (scope.folder || *scope.conversation <= 0)) || scope.folder.value_or(0) < 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto targets = co_await run_db([&, user = *user_id_](sqlite_database& db) { return mark_listed_read(db, user, scope); });
    if (!targets)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!targets->empty())
    {
        publish_personal_view({scope.conversation.value_or(0), "read"});
        for (auto const& target : *targets)
        {
            if (target.advanced)
            {
                co_await publish_read(target.conversation, target.tail, target.personal);
            }
        }
    }
    co_return serialize_json_rpc_field("changed", !targets->empty(), std::move(request.id), response);
}
