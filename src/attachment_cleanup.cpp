#include "attachment_cleanup.hpp"

#include <utility>
#include <sqlite3.h>

std::expected<void, sqlite_error> reserve_attachment_object(sqlite_database& db, std::string_view key, std::int64_t timestamp)
{
    if (auto error = db.exec(R"SQL(
        INSERT INTO attachment_cleanup(object_key,reserved_at)
        SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM files WHERE object_key=?1)
    )SQL",
                             key,
                             timestamp);
        error)
    {
        return std::unexpected(std::move(error));
    }
    if (db.changes() != 1)
    {
        return std::unexpected(sqlite_error{SQLITE_CONSTRAINT, "file object already registered"});
    }
    return {};
}

std::expected<std::vector<std::string>, sqlite_error> claim_attachment_cleanup_batch(sqlite_database& db, std::int64_t cutoff, std::string_view after)
{
    return query_rows(
        db,
        R"SQL(
        UPDATE attachment_cleanup SET reserved_at=0 WHERE object_key IN (
            SELECT object_key FROM attachment_cleanup
            WHERE reserved_at<=?1 AND object_key>?2 AND NOT EXISTS(SELECT 1 FROM attachment_uploads u WHERE u.object_key=attachment_cleanup.object_key)
                AND NOT EXISTS(SELECT 1 FROM bundle_items b WHERE b.object_key=attachment_cleanup.object_key)
                AND NOT EXISTS(SELECT 1 FROM message_attachments m WHERE m.object_key=attachment_cleanup.object_key)
            ORDER BY object_key LIMIT 64
        )
        RETURNING object_key
    )SQL",
        [](sqlite_statement const& row) { return std::string(row.column_text(0)); },
        cutoff,
        after);
}

std::expected<void, sqlite_error> acknowledge_attachment_cleanup(sqlite_database& db, std::string_view key)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    if (auto e =
            db.exec("DELETE FROM files WHERE object_key=?1 AND EXISTS(SELECT 1 FROM attachment_cleanup WHERE object_key=?1 AND reserved_at=0)", key);
        e)
    {
        return std::unexpected(e);
    }
    if (auto error = db.exec("DELETE FROM attachment_cleanup WHERE object_key=?1", key); error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto e = tx->commit(); e)
    {
        return std::unexpected(e);
    }
    return {};
}
