#ifndef CHAT_CLIENT_INCLUDE_CHAT_RPC_ERROR_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_RPC_ERROR_HPP

namespace chat
{

enum class rpc_error : int
{
    kParseError = -32700,
    kInvalidRequest = -32600,
    kMethodNotFound = -32601,
    kInvalidParams = -32602,
    kServerError = -32000,
    kAuthenticationRequired = -32001,
    kUsernameTaken = -32002,
    kAlreadyAuthenticated = -32003,
    kFriendshipRejected = -32004,
    kUserUnavailable = -32005,
    kConversationUnavailable = -32006,
    kMessageUnavailable = -32007,
    kUploadUnavailable = -32008,
    kDeviceAuthenticationRequired = kUploadUnavailable,
    kPermissionDenied = -32009,
    kAvatarUnavailable = -32010,
    kAdministratorLimit = kAvatarUnavailable,
    kAvatarUploadUnavailable = -32011,
    kInviteUnavailable = -32014,
    kGroupSpeechMuted = -32015,
    kLoginSessionInvalid = -32016,
    kCurrentPasswordIncorrect = -32017,
    kPasswordServiceBusy = -32018,
    kTooManyInviteAttempts = -32019,
    kBlockedByPeer = -32020,
    kPeerBlocked = -32021,
    kAccountDeleted = -32022,
};

}

#endif
