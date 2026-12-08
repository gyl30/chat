#ifndef CHAT_CLIENT_INCLUDE_CHAT_DETAIL_WEBSOCKET_LIMITS_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_DETAIL_WEBSOCKET_LIMITS_HPP

#include <cstddef>

namespace chat::detail
{

inline constexpr std::size_t kMaxWebsocketRequestSize = 64 * 1024;

}

#endif
