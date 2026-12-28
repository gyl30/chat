#ifndef CHAT_CLIENT_SRC_LOCAL_ACCOUNT_HPP
#define CHAT_CLIENT_SRC_LOCAL_ACCOUNT_HPP

#include <cstdint>

#include "sqlite_database.hpp"

namespace chat::detail
{
sqlite_error erase_local_account(sqlite_database& journal, std::int64_t user);
}

#endif
