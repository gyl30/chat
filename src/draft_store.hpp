#ifndef CHAT_SRC_DRAFT_STORE_HPP
#define CHAT_SRC_DRAFT_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <vector>

#include <chat/conversation.hpp>

#include "sqlite_database.hpp"

struct saved_draft
{
    chat::conversation_draft draft;
    bool changed = false;
};

std::expected<std::optional<saved_draft>, sqlite_error> save_draft(sqlite_database& db,
                                                                   std::int64_t user,
                                                                   chat::conversation_draft const& draft,
                                                                   std::int64_t now);
std::expected<std::vector<chat::conversation_draft>, sqlite_error> read_drafts(sqlite_database& db, std::int64_t user);

#endif
