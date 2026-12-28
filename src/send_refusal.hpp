#ifndef CHAT_SRC_SEND_REFUSAL_HPP
#define CHAT_SRC_SEND_REFUSAL_HPP

#include <optional>
#include <string_view>

#include <chat/rpc_error.hpp>

#include "conversation_store.hpp"
#include "user_block_store.hpp"

struct send_refusal
{
    chat::rpc_error code;
    std::string_view message;
};

inline constexpr send_refusal kPeerBlockedRefusal{chat::rpc_error::kPeerBlocked, "Peer blocked"};
inline constexpr send_refusal kBlockedByPeerRefusal{chat::rpc_error::kBlockedByPeer, "Blocked by peer"};
inline constexpr send_refusal kAccountDeletedRefusal{chat::rpc_error::kAccountDeleted, "Account deleted"};

inline std::optional<send_refusal> block_refusal(block_relation relation)
{
    switch (relation)
    {
        case block_relation::kPeerBlocked:
            return kPeerBlockedRefusal;
        case block_relation::kBlockedByPeer:
            return kBlockedByPeerRefusal;
        case block_relation::kNone:
            break;
    }
    return std::nullopt;
}

inline std::optional<send_refusal> send_access_refusal(send_access access)
{
    switch (access)
    {
        case send_access::kMuted:
            return send_refusal{chat::rpc_error::kGroupSpeechMuted, "Group speech is muted"};
        case send_access::kPeerBlocked:
            return kPeerBlockedRefusal;
        case send_access::kBlockedByPeer:
            return kBlockedByPeerRefusal;
        case send_access::kAccountDeleted:
            return kAccountDeletedRefusal;
        case send_access::kUnavailable:
        case send_access::kAllowed:
            break;
    }
    return std::nullopt;
}

#endif
