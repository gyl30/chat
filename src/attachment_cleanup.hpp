#ifndef CHAT_SRC_ATTACHMENT_CLEANUP_HPP
#define CHAT_SRC_ATTACHMENT_CLEANUP_HPP

#include <cstdint>
#include <expected>
#include <string>
#include <string_view>
#include <vector>

#include "sqlite_database.hpp"

std::expected<void, sqlite_error> reserve_attachment_object(sqlite_database& db, std::string_view key, std::int64_t timestamp);

std::expected<std::vector<std::string>, sqlite_error> claim_attachment_cleanup_batch(sqlite_database& db,
                                                                                     std::int64_t cutoff,
                                                                                     std::string_view after);

std::expected<void, sqlite_error> acknowledge_attachment_cleanup(sqlite_database& db, std::string_view key);

#endif
