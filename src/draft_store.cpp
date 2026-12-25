#include "draft_store.hpp"

#include <algorithm>
#include <string>

namespace
{

chat::conversation_draft read_draft(sqlite_statement const& row)
{
    return {.conversation = row.column_int64(0),
            .text = std::string(row.column_text(1)),
            .reply_to = row.column_int64(2),
            .markdown = row.column_int64(3) != 0,
            .mention_all = row.column_int64(4) != 0,
            .edited = row.column_int64(5)};
}

constexpr auto kSelectDraft = "SELECT conversation_id,body,reply_to,markdown,mention_all,edited_at FROM conversation_drafts";

}

std::expected<std::optional<saved_draft>, sqlite_error> save_draft(sqlite_database& db,
                                                                   std::int64_t user,
                                                                   chat::conversation_draft const& draft,
                                                                   std::int64_t now)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
    }
    auto changed = exec_changed(db,
                                R"SQL(
        INSERT INTO conversation_drafts(user_id,conversation_id,body,reply_to,markdown,mention_all,edited_at)
        SELECT ?1,?2,?3,
               CASE WHEN EXISTS(SELECT 1 FROM messages WHERE id=?4 AND conversation_id=?2 AND deleted=0 AND id>m.visible_after) THEN ?4 ELSE 0 END,
               ?5,?6,?7
          FROM conversation_members m WHERE m.conversation_id=?2 AND m.user_id=?1
        ON CONFLICT(user_id,conversation_id) DO UPDATE SET body=excluded.body,reply_to=excluded.reply_to,markdown=excluded.markdown,
               mention_all=excluded.mention_all,edited_at=excluded.edited_at
         WHERE excluded.edited_at>conversation_drafts.edited_at)SQL",
                                user,
                                draft.conversation,
                                std::string_view(draft.text),
                                draft.reply_to,
                                static_cast<int>(draft.markdown),
                                static_cast<int>(draft.mention_all),
                                std::min(draft.edited, now));
    if (!changed)
    {
        return std::unexpected(std::move(changed.error()));
    }
    auto stored = query_row(db, std::string(kSelectDraft) + " WHERE user_id=?1 AND conversation_id=?2", read_draft, user, draft.conversation);
    if (!stored)
    {
        return std::unexpected(std::move(stored.error()));
    }
    if (auto committed = tx->commit())
    {
        return std::unexpected(std::move(committed));
    }
    if (!*stored)
    {
        return std::optional<saved_draft>{};
    }
    return saved_draft{std::move(**stored), *changed};
}

std::expected<std::vector<chat::conversation_draft>, sqlite_error> read_drafts(sqlite_database& db, std::int64_t user)
{
    return query_rows(db, std::string(kSelectDraft) + " WHERE user_id=?1 ORDER BY conversation_id", read_draft, user);
}
