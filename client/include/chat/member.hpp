#ifndef CHAT_CLIENT_INCLUDE_CHAT_MEMBER_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_MEMBER_HPP

#include <cstdint>
#include <string>
#include "avatar.hpp"

namespace chat
{

enum class member_role
{
    kMember,
    kAdmin,
    kOwner
};

struct conversation_member
{
    std::int64_t id = 0;
    std::string username;
    member_role role = member_role::kMember;
    avatar_state avatar;
    std::int64_t speech_until = 0;
    std::string nickname{};
    std::string remark{};
    std::int64_t joined_message_id = 0;
};

}

#endif
