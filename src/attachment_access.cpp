#include "attachment_access.hpp"

#include <utility>

std::expected<std::optional<attachment_object>, sqlite_error> find_attachment_object(
    sqlite_database& db, std::int64_t user, std::int64_t conversation, std::int64_t message, std::int64_t item)
{
    auto const read = [](sqlite_statement const& row)
    { return attachment_object{std::string(row.column_text(0)), row.column_int64(1), std::string(row.column_text(2))}; };
    return item ? query_row(db,
                            R"SQL(
        SELECT f.object_key,f.size,f.checksum FROM bundle_items b JOIN files f ON f.object_key=b.object_key
        JOIN messages m ON m.id=b.parent JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE own.user_id=? AND m.conversation_id=? AND m.id=? AND m.id>own.visible_after AND NOT m.deleted AND b.position=?
    )SQL",
                            read,
                            user,
                            conversation,
                            message,
                            item)
                : query_row(db,
                            R"SQL(
        SELECT a.object_key,a.size,a.checksum
        FROM message_attachments ref JOIN files a ON a.object_key=ref.object_key
        JOIN messages m ON m.id=ref.message_id
        JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1
        WHERE m.conversation_id=?2 AND m.id=?3 AND m.id>own.visible_after AND m.deleted=0
    )SQL",
                            read,
                            user,
                            conversation,
                            message);
}
