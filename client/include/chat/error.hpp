#ifndef CHAT_CLIENT_INCLUDE_CHAT_ERROR_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_ERROR_HPP

#include <string>
#include <utility>

#include "rpc_error.hpp"

namespace chat
{

enum class error_kind
{
    kTransport,
    kProtocol,
    kRpc,
    kFileTransfer,
    kLocalStorage,
};

struct error
{
    error_kind kind = error_kind::kProtocol;
    int code = 0;
    std::string message;

    bool is(rpc_error expected) const { return kind == error_kind::kRpc && code == std::to_underlying(expected); }
};

}

#endif
