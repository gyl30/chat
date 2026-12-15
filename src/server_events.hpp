#ifndef CHAT_SRC_SERVER_EVENTS_HPP
#define CHAT_SRC_SERVER_EVENTS_HPP

#include <cstdint>
#include <string>

#include "json_rpc.hpp"

struct conversation_event
{
    std::int64_t conversation = 0;
};

struct conversation_removed_event
{
    std::int64_t conversation = 0;
    bool removed = true;
};

inline simdjson::simdjson_result<std::string> conversation_changed(std::int64_t conversation)
{
    return json_rpc_notification("conversation", conversation_event{conversation});
}

inline simdjson::simdjson_result<std::string> conversation_removed(std::int64_t conversation)
{
    return json_rpc_notification("conversation", conversation_removed_event{conversation});
}

#endif
