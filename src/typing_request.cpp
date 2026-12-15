#include <string>
#include <utility>

#include <chat/typing.hpp>
#include <simdjson.h>

#include "chat_session.hpp"
#include "json_codec.hpp"

boost::capy::task<simdjson::error_code> chat_session::handle_set_typing(json_rpc_request& request, std::string& response)
{
    struct typing_params
    {
        std::int64_t conversation = 0;
        bool typing = false;
    };
    typing_params params;
    if (!request.params.read(params) || params.conversation <= 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    struct notification
    {
        std::string jsonrpc = "2.0";
        std::string method = "typing";
        chat::typing_event params;
    };
    notification value{"2.0", "typing", {params.conversation, *user_id_, username_, params.typing}};
    std::string json;
    auto error = json_codec::to_string(value).get(json);
    if (error)
    {
        co_return error;
    }
    auto const realtime = co_await publish_conversation(params.conversation, std::move(json), true);
    if (realtime == notification_result::kDenied || realtime == notification_result::kFailed)
    {
        auto const denied = realtime == notification_result::kDenied;
        co_return serialize_json_rpc_error(denied ? chat::rpc_error::kConversationUnavailable : chat::rpc_error::kServerError,
                                           denied ? "Communication not allowed" : "Server error",
                                           std::move(request.id),
                                           response);
    }
    co_return serialize_json_rpc_success(
        realtime == notification_result::kDelivered ? "{\"realtime\":true}" : "{\"realtime\":false}", std::move(request.id), response);
}
