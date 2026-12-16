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
        auto query = db.prepare(R"SQL(
            SELECT m.id, m.conversation_id, m.deleted,
                   EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id),
                   EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=m.conversation_id AND user_id=?1),coalesce(m.forward_source,0),m.content
            FROM messages m WHERE m.sender_id=?1 AND m.client_id=?2
        )SQL",
                                message.sender,
                                message.client_id);
        if (!query)
        {
            return std::unexpected(std::move(query.error()));
        }
        auto row = query->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (*row)
        {
            if (query->column_text(6) != message.content() || query->column_int64(1) != message.conversation ||
                query->column_int64(5) != message.forward_source.value_or(0) ||
                (!message.forward_source && query->column_int64(2) == 0 && ((query->column_int64(3) != 0) != attachment)))
            {
                return message_write_outcome{kInvalidClientId};
            }
            if (query->column_int64(4) == 0)
            {
                return message_write_outcome{kUnavailable};
            }
            return message_write_outcome{message_write{query->column_int64(0), false}};
        }
    }

    {
        auto access = can_send_to_conversation(db, message.conversation, message.sender);
        if (!access)
        {
            return std::unexpected(std::move(access.error()));
        }
        if (*access != send_access::kAllowed)
        {
            return message_write_outcome{*access == send_access::kMuted ? kMuted : kUnavailable};
        }
    }

    if (message.mention_all || !message.poll_options.empty())
    {
        auto role = read_group_role(db, message.conversation, message.sender);
        if (!role)
        {
            return std::unexpected(role.error());
        }
        if (!*role || (message.mention_all && **role == chat::member_role::kMember))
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
    auto quote = db.prepare(R"SQL(
        SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE m.conversation_id=?1 AND m.id=?2 AND m.deleted=0 AND own.user_id=?3 AND m.id>own.visible_after
    )SQL",
                            message.conversation,
                            *message.reply_to,
                            message.sender);
    if (!quote)
    {
        return std::unexpected(std::move(quote.error()));
    }
    auto row = quote->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    return *row ? message.reply_to : std::nullopt;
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
    auto source = db.prepare(R"SQL(
        SELECT m.body,coalesce(m.original_sender,m.sender_id),ref.object_key,m.markdown,m.caption FROM readable_messages m
        JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?2
        LEFT JOIN message_attachments ref ON ref.message_id=m.id
        WHERE m.id=?1 AND m.id>own.visible_after AND NOT m.deleted AND m.content='message'
    )SQL",
                             *message.forward_source,
                             message.sender);
    if (!source)
    {
        return std::unexpected(source.error());
    }
    auto row = source->step();
    if (!row)
    {
        return std::unexpected(row.error());
    }
    if (!*row)
    {
        return std::nullopt;
    }
    return message_content{std::string(source->column_text(0)),
                           std::string(source->column_text(4)),
                           std::string(source->column_text(2)),
                           source->column_int64(1),
                           source->column_int64(3) != 0};
}

std::expected<std::optional<std::string>, sqlite_error> load_attachment_name(sqlite_database& db,
                                                                             message_to_write const& message,
                                                                             std::string_view object_key)
{
    auto query = db.prepare(R"SQL(SELECT filename FROM files WHERE object_key=?1 AND uploader_id=?2
              AND NOT EXISTS(SELECT 1 FROM attachment_cleanup WHERE object_key=?1 AND reserved_at=0))SQL",
                            object_key,
                            message.sender);
    if (!query)
    {
        return std::unexpected(query.error());
    }
    auto row = query->step();
    if (!row)
    {
        return std::unexpected(row.error());
    }
    if (!*row)
    {
        return std::nullopt;
    }
    return std::string(query->column_text(0));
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
        if (auto error = db.exec("INSERT INTO message_attachments(message_id,object_key) VALUES(?,?)", id, object_key); error)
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
    auto query = db.prepare(R"SQL(
            SELECT id,conversation_id,deleted,
                EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id),
                EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=m.conversation_id AND user_id=?1)
            FROM messages m WHERE sender_id=?1 AND client_id=?2
        )SQL",
                            user,
                            client_id);
    if (!query)
    {
        return std::unexpected(std::move(query.error()));
    }
    auto row = query->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    if (!*row)
    {
        return std::nullopt;
    }
    return client_message{
        query->column_int64(0), query->column_int64(1), query->column_int64(2) != 0, query->column_int64(3) != 0, query->column_int64(4) != 0};
}
