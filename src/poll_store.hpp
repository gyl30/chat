#ifndef CHAT_SRC_POLL_STORE_HPP
#define CHAT_SRC_POLL_STORE_HPP

#include "sqlite_database.hpp"
#include <chat/message.hpp>

std::expected<chat::poll_summary, sqlite_error> read_poll_summary(sqlite_database& db, std::int64_t message, std::int64_t viewer);

#endif
