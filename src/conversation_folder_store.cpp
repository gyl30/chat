#include "conversation_folder_store.hpp"

std::expected<bool, sqlite_error> create_conversation_folder(sqlite_database& db, std::int64_t user, std::string_view name)
{
    return exec_changed_unless_conflict(
        db,
        "INSERT INTO conversation_folders(owner_id,name,position) SELECT ?1,?2,coalesce(max(position),0)+1 FROM conversation_folders "
        "WHERE owner_id=?1",
        user,
        name);
}

std::expected<bool, sqlite_error> rename_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, std::string_view name)
{
    return exec_changed_unless_conflict(db, "UPDATE conversation_folders SET name=?3 WHERE owner_id=?1 AND id=?2", user, folder, name);
}

std::expected<bool, sqlite_error> delete_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder)
{
    return exec_changed_unless_conflict(db, "DELETE FROM conversation_folders WHERE owner_id=?1 AND id=?2", user, folder);
}

std::expected<bool, sqlite_error> reorder_conversation_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, bool up)
{
    return exec_changed_unless_conflict(db,
                                        R"SQL(WITH ordered AS MATERIALIZED (
            SELECT id,position,CASE WHEN ?3 THEN lag(position) OVER w ELSE lead(position) OVER w END AS neighbor
            FROM conversation_folders WHERE owner_id=?1 WINDOW w AS (ORDER BY position,id)
        ), pair AS MATERIALIZED (SELECT position,neighbor FROM ordered WHERE id=?2 AND neighbor IS NOT NULL)
        UPDATE conversation_folders SET position=CASE WHEN id=?2 THEN (SELECT neighbor FROM pair) ELSE (SELECT position FROM pair) END
        WHERE owner_id=?1 AND position IN (SELECT position FROM pair UNION ALL SELECT neighbor FROM pair))SQL",
                                        user,
                                        folder,
                                        static_cast<int>(up));
}

std::expected<bool, sqlite_error> move_conversation_to_folder(sqlite_database& db, std::int64_t user, std::int64_t folder, std::int64_t conversation)
{
    return exec_changed_unless_conflict(
        db, "UPDATE conversation_members SET folder_id=nullif(?2,0) WHERE user_id=?1 AND conversation_id=?3", user, folder, conversation);
}
