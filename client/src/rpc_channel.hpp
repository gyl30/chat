#ifndef CHAT_CLIENT_SRC_RPC_CHANNEL_HPP
#define CHAT_CLIENT_SRC_RPC_CHANNEL_HPP

#include <expected>
#include <functional>
#include <string>

#include <simdjson.h>

#include <chat/error.hpp>

#include "rpc_payload.hpp"

namespace chat::detail
{
using response_handler = std::function<void(std::expected<simdjson::dom::element, error>)>;
using request_sender = std::function<void(std::string, request_params, response_handler)>;
}

#endif
