#ifndef CHAT_CLIENT_SRC_RPC_CHANNEL_HPP
#define CHAT_CLIENT_SRC_RPC_CHANNEL_HPP

#include <expected>
#include <functional>
#include <string>

#include <simdjson.h>

#include <chat/error.hpp>
#include <chat/message.hpp>

#include "rpc_payload.hpp"

namespace chat::detail
{
using response_handler = std::function<void(std::expected<simdjson::dom::element, error>)>;
using request_sender = std::function<void(std::string, request_params, response_handler)>;

inline error local_storage_error(std::string message) { return make_error(error_kind::kLocalStorage, std::move(message)); }

inline message read_receipt(simdjson::dom::element response)
{
    message value;
    read_payload(response, value);
    bool hidden = false;
    read_member(find_field(response, "hidden"), hidden);
    value.acknowledgement_only = hidden;
    return value;
}
}

#endif
