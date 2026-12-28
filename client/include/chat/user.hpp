#ifndef CHAT_CLIENT_INCLUDE_CHAT_USER_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_USER_HPP

#include <cstdint>
#include <string>
#include "avatar.hpp"

namespace chat
{

struct user
{
    std::int64_t id = 0;
    std::string username;
    avatar_state avatar;
    std::string nickname{};
};

struct block_update
{
    chat::user user;
    bool blocked = false;
};

struct user_profile
{
    std::int64_t id;
    std::string username;
    std::string nickname;
    std::string signature;
};

}

#endif
