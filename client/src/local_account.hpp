#ifndef CHAT_CLIENT_SRC_LOCAL_ACCOUNT_HPP
#define CHAT_CLIENT_SRC_LOCAL_ACCOUNT_HPP

#include <cstdint>
#include <optional>
#include <string>

#include "sqlite_database.hpp"

namespace chat::detail
{
struct saved_login
{
    std::string token;
    std::int64_t user = 0;
};

std::optional<saved_login> find_login(sqlite_database& journal, std::string const& username);
sqlite_error save_login(sqlite_database& journal, std::string const& username, saved_login const& login);
sqlite_error erase_local_account(sqlite_database& journal, std::int64_t user);
}

#endif
