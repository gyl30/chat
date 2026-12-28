#include "member_preference_store.hpp"

std::expected<bool, sqlite_error> set_conversation_pinned(sqlite_database& db, std::int64_t user, std::int64_t conversation, bool pinned)
{
    return exec_changed(
        db, "UPDATE conversation_members SET pinned=?3 WHERE conversation_id=?1 AND user_id=?2", conversation, user, static_cast<int>(pinned));
}

std::expected<bool, sqlite_error> set_notification_level(
    sqlite_database& db, std::int64_t user, std::int64_t conversation, std::int64_t level, std::int64_t until)
{
    return exec_changed(db,
                        "UPDATE conversation_members SET notification_level=?3,mute_until=?4 WHERE conversation_id=?1 AND user_id=?2",
                        conversation,
                        user,
                        level,
                        until);
}

std::expected<bool, sqlite_error> set_unread_mark(sqlite_database& db, std::int64_t user, std::int64_t conversation, bool marked)
{
    return exec_changed(db,
                        R"SQL(UPDATE conversation_members SET unread_mark_message_id=CASE WHEN ?3 THEN
            (SELECT coalesce(max(id),0) FROM messages WHERE conversation_id=?1) END WHERE conversation_id=?1 AND user_id=?2)SQL",
                        conversation,
                        user,
                        static_cast<int>(marked));
}

std::expected<bool, sqlite_error> hide_conversation(sqlite_database& db, std::int64_t user, std::int64_t conversation)
{
    return exec_changed(db,
                        "UPDATE conversation_members SET hidden_at=(SELECT activity FROM conversations WHERE id=?1) WHERE conversation_id=?1 AND "
                        "user_id=?2",
                        conversation,
                        user);
}

std::expected<std::optional<std::int64_t>, sqlite_error> clear_conversation_history(sqlite_database& db,
                                                                                    std::int64_t user,
                                                                                    std::int64_t conversation,
                                                                                    std::int64_t through)
{
    return query_row(
        db,
        R"SQL(UPDATE conversation_members SET cleared_message_id=max(cleared_message_id,?3),
                    unread_mark_message_id=CASE WHEN unread_mark_message_id>?3 THEN unread_mark_message_id END
                WHERE conversation_id=?1 AND user_id=?2 AND (?3=0 OR EXISTS(SELECT 1 FROM messages WHERE id=?3 AND conversation_id=?1))
                RETURNING cleared_message_id)SQL",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        conversation,
        user,
        through);
}

std::expected<std::vector<read_target>, sqlite_error> mark_listed_read(sqlite_database& db, std::int64_t user, read_scope const& scope)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto targets = query_rows(
        db,
        R"SQL(WITH targets AS MATERIALIZED (
        SELECT conversation_id,last_read_message_id,unread_mark_message_id,coalesce(
            (SELECT max(m.id) FROM messages m WHERE m.conversation_id=own.conversation_id AND m.id>own.visible_after AND m.deleted=0),0) AS tail
        FROM listed_conversation_members own WHERE user_id=?1 AND (?2 IS NULL OR conversation_id=?2)
            AND (?3 IS NULL OR coalesce(folder_id,0)=?3)
        ) SELECT conversation_id,tail,tail>last_read_message_id,(SELECT kind='channel' FROM conversations WHERE id=targets.conversation_id)
        FROM targets
        WHERE tail>last_read_message_id OR unread_mark_message_id IS NOT NULL)SQL",
        [](sqlite_statement const& row)
        { return read_target{row.column_int64(0), row.column_int64(1), row.column_int64(2) != 0, row.column_int64(3) != 0}; },
        user,
        scope.conversation,
        scope.folder);
    if (!targets)
    {
        return std::unexpected(targets.error());
    }
    for (auto const& target : *targets)
    {
        if (auto err = db.exec("UPDATE conversation_members SET last_read_message_id=max(last_read_message_id,?3),unread_mark_message_id=NULL WHERE "
                               "conversation_id=?1 AND user_id=?2",
                               target.conversation,
                               user,
                               target.tail);
            err)
        {
            return std::unexpected(err);
        }
    }
    if (auto err = tx->commit(); err)
    {
        return std::unexpected(err);
    }
    return targets;
}
