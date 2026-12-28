#include "message_store.hpp"
#include "bundle_store.hpp"
#include "conversation_store.hpp"
#include "sqlite_mentions.hpp"
#include "timestamp.hpp"

#include <sqlite3.h>
#include <utility>

std::expected<std::optional<message_write_outcome>, sqlite_error> check_message_write(sqlite_database& db,
                                                                                      message_to_write const& message,
                                                                                      bool attachment)
{
    using enum message_write_rejection;
    if (message.client_id <= 0)
    {
        return message_write_outcome{kInvalidClientId};
    }
    {
        auto existing = query_row(
            db,
            R"SQL(
            SELECT m.id, m.conversation_id, m.deleted,
                   EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id),
                   EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=m.conversation_id AND user_id=?1),coalesce(m.forward_source,0),m.content
            FROM messages m WHERE m.sender_id=?1 AND m.client_id=?2
        )SQL",
            [&](sqlite_statement const& row)
            {
                if (row.column_text(6) != message.content() || row.column_int64(1) != message.conversation ||
                    row.column_int64(5) != message.forward_source.value_or(0) ||
                    (!message.forward_source && row.column_int64(2) == 0 && ((row.column_int64(3) != 0) != attachment)))
                {
                    return message_write_outcome{kInvalidClientId};
                }
                if (row.column_int64(4) == 0)
                {
                    return message_write_outcome{kUnavailable};
                }
                return message_write_outcome{message_write{row.column_int64(0), false}};
            },
            message.sender,
            message.client_id);
        if (!existing || *existing)
        {
            return existing;
        }
    }

    {
        auto access = can_send_to_conversation(db, message.conversation, message.sender);
        if (!access)
        {
            return std::unexpected(std::move(access.error()));
        }
        switch (*access)
        {
            case send_access::kAllowed:
                break;
            case send_access::kMuted:
                return message_write_outcome{kMuted};
            case send_access::kPeerBlocked:
                return message_write_outcome{kPeerBlocked};
            case send_access::kBlockedByPeer:
                return message_write_outcome{kBlockedByPeer};
            case send_access::kAccountDeleted:
                return message_write_outcome{kAccountDeleted};
            case send_access::kUnavailable:
                return message_write_outcome{kUnavailable};
        }
    }

    if (message.mention_all || !message.poll_options.empty())
    {
        auto allowed = row_exists(db,
                                  R"SQL(
            SELECT 1 FROM conversations c JOIN conversation_members own ON own.conversation_id=c.id
            WHERE c.id=?1 AND own.user_id=?2 AND (
                (c.kind='group' AND (NOT ?3 OR c.owner_id=?2 OR own.is_admin)) OR
                (c.kind='channel' AND NOT ?3 AND c.owner_id=?2))
        )SQL",
                                  message.conversation,
                                  message.sender,
                                  int(message.mention_all));
        if (!allowed)
        {
            return std::unexpected(allowed.error());
        }
        if (!*allowed)
        {
            return message_write_outcome{kUnavailable};
        }
    }
    return std::nullopt;
}

namespace
{
std::expected<std::optional<std::int64_t>, sqlite_error> visible_reply(sqlite_database& db, message_to_write const& message)
{
    if (!message.reply_to)
    {
        return std::nullopt;
    }
    return row_exists(db,
                      R"SQL(
        SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE m.conversation_id=?1 AND m.id=?2 AND m.deleted=0 AND own.user_id=?3 AND m.id>own.visible_after
    )SQL",
                      message.conversation,
                      *message.reply_to,
                      message.sender)
        .transform([&](bool visible) { return visible ? message.reply_to : std::nullopt; });
}

struct message_content
{
    std::string body;
    std::string caption;
    std::string source_key;
    std::optional<std::int64_t> original_sender;
    bool markdown = false;
};

std::expected<std::optional<message_content>, sqlite_error> load_forward_source(sqlite_database& db, message_to_write const& message)
{
    return query_row(
        db,
        R"SQL(
        SELECT m.body,coalesce(m.original_sender,m.sender_id),ref.object_key,m.markdown,m.caption FROM readable_messages m
        JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?2
        LEFT JOIN message_attachments ref ON ref.message_id=m.id
        WHERE m.id=?1 AND m.id>own.visible_after AND NOT m.deleted AND m.content='message'
    )SQL",
        [](sqlite_statement const& row)
        {
            return message_content{std::string(row.column_text(0)),
                                   std::string(row.column_text(4)),
                                   std::string(row.column_text(2)),
                                   row.column_int64(1),
                                   row.column_int64(3) != 0};
        },
        *message.forward_source,
        message.sender);
}

std::expected<std::optional<std::string>, sqlite_error> load_attachment_name(sqlite_database& db,
                                                                             message_to_write const& message,
                                                                             std::string_view object_key)
{
    return query_row(
        db,
        R"SQL(SELECT filename FROM files WHERE object_key=?1 AND uploader_id=?2
              AND NOT EXISTS(SELECT 1 FROM attachment_cleanup WHERE object_key=?1 AND reserved_at=0))SQL",
        [](sqlite_statement const& row) { return std::string(row.column_text(0)); },
        object_key,
        message.sender);
}

sqlite_error insert_poll(sqlite_database& db, std::int64_t id, message_to_write const& message)
{
    if (auto error = db.exec("INSERT INTO polls(message,anonymous,multiple,correct,explanation) VALUES(?,?,?,?,?)",
                             id,
                             int(message.settings.anonymous),
                             int(message.settings.multiple),
                             message.settings.correct,
                             message.settings.explanation);
        error)
    {
        return error;
    }
    int position = 0;
    for (auto const& label : message.poll_options)
    {
        if (auto error = db.exec("INSERT INTO poll_options(message,position,label) VALUES(?,?,?)", id, ++position, label); error)
        {
            return error;
        }
    }
    return {};
}

constexpr auto kInsertAttachment = R"SQL(
    INSERT INTO message_attachments(message_id,object_key,conversation_id,kind) VALUES(?1,?2,?3,
        (SELECT CASE WHEN duration_ms IS NOT NULL THEN 'voice' WHEN instr(media_type,'image/')=1 THEN 'image' ELSE 'file' END
         FROM files WHERE object_key=?2))
)SQL";
}

std::expected<message_write_outcome, sqlite_error> insert_message(sqlite_database& db, message_to_write const& message, std::string_view object_key)
{
    auto preflight = check_message_write(db, message, !object_key.empty());
    if (!preflight)
    {
        return std::unexpected(std::move(preflight.error()));
    }
    if (*preflight)
    {
        return **preflight;
    }

    message_content content;
    content.markdown = message.markdown;
    if (message.forward_source)
    {
        auto source = load_forward_source(db, message);
        if (!source)
        {
            return std::unexpected(source.error());
        }
        if (!*source)
        {
            return message_write_outcome{message_write_rejection::kUnavailable};
        }
        content = std::move(**source);
        object_key = content.source_key;
    }
    else if (!object_key.empty())
    {
        auto name = load_attachment_name(db, message, object_key);
        if (!name)
        {
            return std::unexpected(name.error());
        }
        if (!*name)
        {
            return message_write_outcome{message_write_rejection::kUnavailable};
        }
        content.body = std::move(**name);
        content.caption = message.caption;
    }
    auto reply = visible_reply(db, message);
    if (!reply)
    {
        return std::unexpected(std::move(reply.error()));
    }
    auto const now = epoch_milliseconds();
    if (auto error = db.exec(R"SQL(
        INSERT INTO messages(sender_id,conversation_id,client_id,body,reply_to_id,created_at,forward_source,original_sender,markdown,mention_all,content,caption)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,nullif(?12,''))
    )SQL",
                             message.sender,
                             message.conversation,
                             message.client_id,
                             message.forward_source || !object_key.empty() ? std::string_view(content.body) : message.text,
                             *reply,
                             now,
                             message.forward_source,
                             content.original_sender,
                             int(content.markdown),
                             int(message.mention_all),
                             message.content(),
                             std::string_view(content.caption));
        error)
    {
        return std::unexpected(std::move(error));
    }
    auto const id = db.last_insert_rowid();
    if (!message.poll_options.empty())
    {
        if (auto error = insert_poll(db, id, message); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (!message.bundle.empty())
    {
        auto copied = store_bundle(db, id, message.sender, message.bundle);
        if (!copied)
        {
            return std::unexpected(copied.error());
        }
        if (!*copied)
        {
            return message_write_rejection::kUnavailable;
        }
    }
    if (message.content() == "message" && object_key.empty() && message.text.contains('@'))
    {
        if (auto error = replace_message_mentions(db, message.conversation, id, message.text); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (!object_key.empty())
    {
        if (auto error = db.exec(kInsertAttachment, id, object_key, message.conversation); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = db.exec("UPDATE conversations SET activity=max(activity+1,?1) WHERE id=?2", now, message.conversation); error)
    {
        return std::unexpected(std::move(error));
    }
    return message_write{id, true};
}

std::expected<std::optional<client_message>, sqlite_error> find_client_message(sqlite_database& db, std::int64_t user, std::int64_t client_id)
{
    return query_row(
        db,
        R"SQL(
            SELECT id,conversation_id,deleted,
                EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id),
                EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=m.conversation_id AND user_id=?1)
            FROM messages m WHERE sender_id=?1 AND client_id=?2
        )SQL",
        [](sqlite_statement const& row)
        {
            return client_message{
                row.column_int64(0), row.column_int64(1), row.column_int64(2) != 0, row.column_int64(3) != 0, row.column_int64(4) != 0};
        },
        user,
        client_id);
}
