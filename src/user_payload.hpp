#ifndef CHAT_SRC_USER_PAYLOAD_HPP
#define CHAT_SRC_USER_PAYLOAD_HPP

#include <chat/user.hpp>

struct user_payload
{
    std::int64_t id;
    std::string username;
    std::int64_t avatar_revision;
    bool has_avatar;
    std::string nickname;
};

inline user_payload make_user_payload(chat::user const& user)
{
    return {user.id, user.username, user.avatar.revision, user.avatar.present, user.nickname};
}

#endif
