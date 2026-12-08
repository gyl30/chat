#ifndef CHAT_CLIENT_INCLUDE_CHAT_ERROR_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_ERROR_HPP

#include <string>

namespace chat
{

inline constexpr int kGroupSpeechMuted = -32015;
inline constexpr int kConversationUnavailable = -32006;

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
};

}

#endif
