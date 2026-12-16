#include "message_history.hpp"
#include "poll_store.hpp"

#include <algorithm>
#include <limits>
#include <span>
#include <utility>

#include "timestamp.hpp"

namespace
{
constexpr std::size_t kPageSize = 50;
std::string_view category_predicate(chat::message_category kind)
{
    using enum chat::message_category;
    switch (kind)
    {
        case kImages:
            return " AND instr(a.media_type,'image/')=1";
        case kFiles:
            return " AND a.object_key IS NOT NULL AND instr(a.media_type,'image/')<>1";
        case kLinks:
            return " AND (m.body LIKE '%http://%' OR m.body LIKE '%https://%')";
        case kAll:
            return "";
    }
    return "";
}

constexpr std::string_view kMessageColumns = R"SQL(
    SELECT m.id,m.sender_id,u.username,u.avatar_revision,avatar.user_id IS NOT NULL,
           m.body,m.created_at,m.edited_at,m.deleted,m.reaction_revision,m.client_id,
           r.id,r.sender_id,author.username,substr(r.body,1,160),r.edited_at,r.deleted,
           a.filename,a.media_type,a.size,a.object_key,coalesce(nullif(origin.nickname,''),origin.username),u.nickname,author.nickname,origin.id,m.markdown,m.mention_all,m.content,m.caption
    FROM readable_messages m JOIN users u ON u.id=m.sender_id
    JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
    LEFT JOIN users origin ON origin.id=m.original_sender AND m.deleted=0
    LEFT JOIN user_avatars avatar ON avatar.user_id=u.id
    LEFT JOIN readable_messages r ON r.id=m.reply_to_id AND r.id>own.visible_after
    LEFT JOIN users author ON author.id=r.sender_id
    LEFT JOIN message_attachments ref ON ref.message_id=m.id AND m.deleted=0
    LEFT JOIN files a ON a.object_key=ref.object_key
)SQL";

std::string contains(std::string_view column, std::string_view parameter)
{
    auto const query = std::string("chat_lower(?") + std::string(parameter) + ")";
    return "chat_search_contains(" + std::string(column) + "," + query + ",chat_search_literal(" + query + "))";
}

std::string matches(std::string_view parameter)
{
    return "(" + contains("m.body", parameter) + " OR " + contains("coalesce(m.caption,'')", parameter) + ")";
}

std::string excerpt(std::string_view column, std::string_view parameter)
{
    auto const p = std::string(parameter);
    auto const c = std::string(column);
    return "substr(" + c + ",max(1,instr(chat_lower(" + c + "),chat_lower(?" + p + "))-32),160)";
}

std::string snippet(std::string_view parameter)
{
    auto const p = std::string(parameter);
    return "CASE WHEN m.caption IS NOT NULL AND ?" + p + "<>'' AND instr(chat_lower(m.body),chat_lower(?" + p + "))=0 THEN " +
           excerpt("m.caption", parameter) + " ELSE " + excerpt("m.body", parameter) + " END";
}

std::optional<std::int64_t> optional_integer(sqlite_statement const& row, int column)
{
    return row.column_is_null(column) ? std::nullopt : std::optional(row.column_int64(column));
}

std::expected<void, sqlite_error> populate_interactions(sqlite_database& db, std::span<chat::message> messages, std::int64_t viewer)
{
    if (messages.empty())
    {
        return {};
    }
    std::string ids = "[";
    for (auto& message : messages)
    {
        if (message.content == "poll" && !message.deleted)
        {
            auto summary = read_poll_summary(db, message.id, viewer);
            if (!summary)
            {
                return std::unexpected(summary.error());
            }
            message.poll = std::move(*summary);
        }
        if (ids.size() != 1)
        {
            ids.push_back(',');
        }
        ids.append(std::to_string(message.id));
    }
    ids.push_back(']');
    auto reactions = db.prepare(R"SQL(
        SELECT r.message_id,r.emoji,r.user_id
        FROM json_each(?1) page JOIN message_reactions r ON r.message_id=page.value
        ORDER BY r.message_id,r.emoji,r.user_id
    )SQL",
                                ids);
    if (!reactions)
    {
        return std::unexpected(std::move(reactions.error()));
    }
    for (;;)
    {
        auto row = reactions->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            break;
        }
        auto& message = *std::ranges::lower_bound(messages, reactions->column_int64(0), {}, &chat::message::id);
        auto const emoji = reactions->column_text(1);
        if (message.reactions.empty() || message.reactions.back().emoji != emoji)
        {
            message.reactions.push_back({std::string(emoji), {}});
        }
        message.reactions.back().users.push_back(reactions->column_int64(2));
    }

    auto mentions = db.prepare(R"SQL(
        SELECT mention.message_id,u.id,u.username
        FROM json_each(?1) page JOIN message_mentions mention ON mention.message_id=page.value
        JOIN users u ON u.id=mention.user_id
        ORDER BY mention.message_id,u.id
    )SQL",
                               ids);
    if (!mentions)
    {
        return std::unexpected(std::move(mentions.error()));
    }
    for (;;)
    {
        auto row = mentions->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            return {};
        }
        auto& message = *std::ranges::lower_bound(messages, mentions->column_int64(0), {}, &chat::message::id);
        message.mentions.push_back({mentions->column_int64(1), std::string(mentions->column_text(2))});
    }
}

chat::message read_message_row(sqlite_statement const& row, std::int64_t user, std::int64_t conversation)
{
    chat::message message;
    message.id = row.column_int64(0);
    message.markdown = row.column_int64(25) != 0;
    message.content = row.column_text(27);
    message.conversation = conversation;
    message.from = row.column_int64(1);
    message.username = row.column_text(2);
    message.nickname = row.column_text(22);
    message.avatar = {row.column_int64(3), row.column_int64(4) != 0};
    message.text = row.column_text(5);
    message.forwarded_user = row.column_int64(24);
    message.forwarded_from = row.column_text(21);
    message.timestamp = row.column_int64(6);
    message.edited_at = optional_integer(row, 7);
    message.deleted = row.column_int64(8) != 0;
    message.mention_all = !message.deleted && row.column_int64(26) != 0;
    message.reaction_revision = row.column_int64(9);
    if (user == message.from)
    {
        message.client_id = optional_integer(row, 10);
    }
    if (!row.column_is_null(11))
    {
        message.reply = chat::quoted_message{row.column_int64(11),
                                             row.column_int64(12),
                                             std::string(row.column_text(13)),
                                             std::string(row.column_text(14)),
                                             optional_integer(row, 15),
                                             row.column_int64(16) != 0,
                                             std::string(row.column_text(23))};
    }
    if (!row.column_is_null(17))
    {
        message.attachment = chat::attachment_info{
            std::string(row.column_text(17)), std::string(row.column_text(18)), row.column_int64(19), std::string(row.column_text(20))};
        message.caption = row.column_text(28);
    }
    return message;
}
}

std::expected<std::optional<chat::messages_result>, sqlite_error> read_message_history(sqlite_database& db,
                                                                                       std::int64_t user,
                                                                                       std::int64_t conversation,
                                                                                       std::optional<std::int64_t> before,
                                                                                       std::optional<std::int64_t> after,
                                                                                       std::string_view search,
                                                                                       std::optional<std::int64_t> around,
                                                                                       std::optional<chat::message_category> category,
                                                                                       bool capture_unread,
                                                                                       std::size_t limit)
{
    auto snapshot = sqlite_transaction::begin_read(db);
    if (!snapshot)
    {
        return std::unexpected(std::move(snapshot.error()));
    }
    auto readers = db.prepare(R"SQL(
            SELECT m.user_id,CASE WHEN m.last_read_message_id>own.visible_after THEN m.last_read_message_id ELSE 0 END,own.visible_after,(own.hidden_at>=c.activity)
            FROM conversation_members own JOIN conversation_members m ON m.conversation_id=own.conversation_id
            JOIN conversations c ON c.id=own.conversation_id
            WHERE own.conversation_id=?1 AND own.user_id=?2
              AND (?3 IS NULL OR (?3>own.visible_after AND EXISTS(
                  SELECT 1 FROM messages WHERE id=?3 AND conversation_id=?1 AND deleted=0)))
            ORDER BY m.user_id
        )SQL",
                              conversation,
                              user,
                              around);
    if (!readers)
    {
        return std::unexpected(std::move(readers.error()));
    }

    chat::messages_result result;
    for (;;)
    {
        auto row = readers->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            break;
        }
        result.visible_after = readers->column_int64(2);
        result.hidden = readers->column_int64(3) != 0;
        auto const reader = readers->column_int64(0);
        result.read_positions.push_back({reader, readers->column_int64(1)});
    }
    if (result.read_positions.empty())
    {
        return std::nullopt;
    }

    if (capture_unread)
    {
        auto const own = std::ranges::find(result.read_positions, user, &chat::read_position::user);
        auto unread = db.prepare(R"SQL(
            SELECT id FROM messages WHERE conversation_id=?1 AND id>?2 AND deleted=0 AND sender_id<>?3
            ORDER BY id LIMIT 1
        )SQL",
                                 conversation,
                                 std::max(own->message, result.visible_after),
                                 user);
        if (!unread)
        {
            return std::unexpected(std::move(unread.error()));
        }
        auto row = unread->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (*row)
        {
            result.first_unread = unread->column_int64(0);
            around = result.first_unread;
        }
    }

    auto read_page = [&](std::string_view range, std::int64_t cursor, std::size_t limit) -> std::expected<bool, sqlite_error>
    {
        std::string query(kMessageColumns);
        query += "WHERE m.conversation_id=?2 AND (?5='' OR (m.deleted=0 AND " + matches("5") + "))";
        if (category)
        {
            query += " AND m.deleted=0";
            query += category_predicate(*category);
        }
        query += " AND ";
        query += range;
        query += " LIMIT ?4";
        auto page = db.prepare(query, user, conversation, cursor, static_cast<std::int64_t>(limit + 1), search);
        if (!page)
        {
            return std::unexpected(std::move(page.error()));
        }
        for (std::size_t count = 0;; ++count)
        {
            auto row = page->step();
            if (!row)
            {
                return std::unexpected(std::move(row.error()));
            }
            if (!*row)
            {
                return false;
            }
            if (count == limit)
            {
                return true;
            }
            result.messages.push_back(read_message_row(*page, user, conversation));
        }
    };
    auto more = read_page(after ? "m.id>?3 ORDER BY m.id ASC" : "m.id<?3 ORDER BY m.id DESC",
                          around.value_or(after.value_or(before.value_or(std::numeric_limits<std::int64_t>::max()))),
                          around ? 20 : limit);
    if (!more)
    {
        return std::unexpected(std::move(more.error()));
    }
    result.has_more = *more;
    result.has_newer = after.has_value() && *more;
    if (!after)
    {
        std::ranges::reverse(result.messages);
    }
    if (around)
    {
        auto newer = read_page("m.id>=?3 ORDER BY m.id ASC", *around, 21);
        if (!newer)
        {
            return std::unexpected(std::move(newer.error()));
        }
        result.has_newer = *newer;
    }
    if (auto populated = populate_interactions(db, result.messages, user); !populated)
    {
        return std::unexpected(std::move(populated.error()));
    }
    if (auto error = snapshot->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}

std::expected<std::optional<chat::message>, sqlite_error> read_message(sqlite_database& db,
                                                                       std::int64_t user,
                                                                       std::int64_t conversation,
                                                                       std::int64_t message)
{
    std::string query(kMessageColumns);
    query += "WHERE m.conversation_id=?2 AND m.id=?3";
    auto statement = db.prepare(query, user, conversation, message);
    if (!statement)
    {
        return std::unexpected(std::move(statement.error()));
    }
    auto row = statement->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    if (!*row)
    {
        return std::nullopt;
    }
    auto result = read_message_row(*statement, user, conversation);
    if (auto populated = populate_interactions(db, std::span(&result, 1), user); !populated)
    {
        return std::unexpected(std::move(populated.error()));
    }
    return result;
}

std::expected<std::optional<read_position_change>, sqlite_error> update_read_position(sqlite_database& db,
                                                                                      std::int64_t user,
                                                                                      std::int64_t conversation,
                                                                                      std::int64_t message)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto update = db.prepare(R"SQL(
        UPDATE conversation_members SET last_read_message_id=?3
        WHERE conversation_id=?1 AND user_id=?2 AND last_read_message_id<?3
          AND ?3>visible_after AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND id=?3)
        RETURNING last_read_message_id
    )SQL",
                             conversation,
                             user,
                             message);
    if (!update)
    {
        return std::unexpected(std::move(update.error()));
    }
    auto row = update->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    read_position_change change{};
    if (*row)
    {
        change = {update->column_int64(0), true};
        if (auto end = update->step(); !end)
        {
            return std::unexpected(std::move(end.error()));
        }
    }
    else
    {
        update = sqlite_statement{};
        auto current = db.prepare(R"SQL(
            SELECT last_read_message_id FROM conversation_members
            WHERE conversation_id=?1 AND user_id=?2
              AND ?3>visible_after AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND id=?3)
        )SQL",
                                  conversation,
                                  user,
                                  message);
        if (!current)
        {
            return std::unexpected(std::move(current.error()));
        }
        auto existing = current->step();
        if (!existing)
        {
            return std::unexpected(std::move(existing.error()));
        }
        if (!*existing)
        {
            return std::nullopt;
        }
        change = {current->column_int64(0), false};
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return change;
}

std::expected<std::vector<chat::message_search_scope>, sqlite_error> read_message_search_scopes(sqlite_database& db, std::int64_t user)
{
    auto query = db.prepare(R"SQL(
        SELECT c.id,coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username)
        FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
        LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        WHERE own.user_id=?1 ORDER BY c.activity DESC,c.id DESC
    )SQL",
                            user);
    if (!query)
    {
        return std::unexpected(query.error());
    }
    std::vector<chat::message_search_scope> scopes;
    for (;;)
    {
        auto row = query->step();
        if (!row)
        {
            return std::unexpected(row.error());
        }
        if (!*row)
        {
            return scopes;
        }
        scopes.push_back({query->column_int64(0), std::string(query->column_text(1))});
    }
}

std::expected<chat::message_search_page, sqlite_error> search_all_messages(sqlite_database& db,
                                                                           std::int64_t user,
                                                                           chat::message_search_filter const& filter,
                                                                           std::optional<std::int64_t> before)
{
    std::string sql = "WITH hits AS MATERIALIZED (SELECT m.id FROM ";
    if (filter.mentions_me)
    {
        sql += R"SQL((SELECT message_id FROM message_mentions WHERE user_id=?1 AND message_id<coalesce(?3,9223372036854775807)
            UNION SELECT id FROM messages WHERE mention_all AND deleted=0 AND sender_id<>?1 AND id<coalesce(?3,9223372036854775807)) mention CROSS JOIN readable_messages m ON m.id=mention.message_id
            CROSS JOIN conversation_members own ON own.conversation_id=m.conversation_id)SQL";
    }
    else
    {
        sql += "conversation_members own CROSS JOIN readable_messages m ON m.conversation_id=own.conversation_id";
    }
    using enum chat::message_category;
    if (filter.category == kImages || filter.category == kFiles)
    {
        sql += " LEFT JOIN message_attachments ref ON ref.message_id=m.id LEFT JOIN files a ON a.object_key=ref.object_key";
    }
    sql += R"SQL(
            WHERE own.user_id=?1 AND m.id>own.visible_after AND m.id<=coalesce(?3-1,9223372036854775807)
              AND m.deleted=0
              AND (?6 IS NULL OR m.sender_id=?6)
              AND (?7 IS NULL OR m.created_at>=?7)
              AND (?8 IS NULL OR m.created_at<?8)
    )SQL";
    if (filter.conversation)
    {
        sql += " AND own.conversation_id=?5";
    }
    if (!filter.query.empty())
    {
        sql += " AND " + matches("2");
    }
    sql += category_predicate(filter.category);
    sql += filter.mentions_me ? " ORDER BY mention.message_id DESC LIMIT ?4)" : " ORDER BY m.id DESC LIMIT ?4)";
    sql += R"SQL(
        SELECT c.id,m.id,m.sender_id,m.created_at,coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username),coalesce(nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=u.id),''),nullif(u.nickname,''),u.username),
               )SQL";
    sql += snippet("2");
    sql += R"SQL(
        FROM hits JOIN readable_messages m ON m.id=hits.id JOIN conversations c ON c.id=m.conversation_id
        JOIN users u ON u.id=m.sender_id LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        ORDER BY m.id DESC
    )SQL";
    auto page = db.prepare(
        sql, user, filter.query, before, static_cast<std::int64_t>(kPageSize + 1), filter.conversation, filter.sender, filter.start, filter.end);
    if (!page)
    {
        return std::unexpected(std::move(page.error()));
    }
    chat::message_search_page result;
    for (;;)
    {
        auto row = page->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            break;
        }
        if (result.messages.size() == kPageSize)
        {
            result.next_before = result.messages.back().id;
            break;
        }
        result.messages.push_back({
            .conversation = page->column_int64(0),
            .id = page->column_int64(1),
            .from = page->column_int64(2),
            .timestamp = page->column_int64(3),
            .title = std::string(page->column_text(4)),
            .username = std::string(page->column_text(5)),
            .snippet = std::string(page->column_text(6)),
        });
    }
    return result;
}

std::expected<std::optional<bool>, sqlite_error> set_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message, bool bookmarked)
{
    if (!bookmarked)
    {
        auto removed = db.prepare("DELETE FROM message_bookmarks WHERE user_id=?1 AND message_id=?2 RETURNING id", user, message);
        if (!removed)
        {
            return std::unexpected(std::move(removed.error()));
        }
        auto row = removed->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (*row)
        {
            auto done = removed->step();
            if (!done)
            {
                return std::unexpected(std::move(done.error()));
            }
        }
        return *row;
    }

    auto added = db.prepare(R"SQL(
        INSERT INTO message_bookmarks(user_id,message_id,created_at)
        SELECT ?1,m.id,?3 FROM messages m
        JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
        WHERE m.id=?2 AND m.deleted=0
        ON CONFLICT(user_id,message_id) DO NOTHING RETURNING id
    )SQL",
                            user,
                            message,
                            epoch_milliseconds());
    if (!added)
    {
        return std::unexpected(std::move(added.error()));
    }
    auto row = added->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    if (*row)
    {
        return added->step().transform([](bool) { return std::optional(true); });
    }

    auto visible = db.prepare(R"SQL(
        SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE own.user_id=?1 AND m.id=?2 AND m.id>own.visible_after AND m.deleted=0
    )SQL",
                              user,
                              message);
    if (!visible)
    {
        return std::unexpected(std::move(visible.error()));
    }
    return visible->step().transform([](bool allowed) -> std::optional<bool> { return allowed ? std::optional(false) : std::nullopt; });
}

std::expected<bool, sqlite_error> has_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message)
{
    auto statement = db.prepare("SELECT 1 FROM message_bookmarks WHERE user_id=?1 AND message_id=?2", user, message);
    return statement ? statement->step() : std::unexpected(std::move(statement.error()));
}

std::expected<chat::bookmark_page, sqlite_error> read_message_bookmarks(sqlite_database& db,
                                                                        std::int64_t user,
                                                                        std::string_view query,
                                                                        std::optional<std::int64_t> before)
{
    auto const sql = R"SQL(
        SELECT b.id,b.message_id,b.created_at,c.id,m.sender_id,m.created_at,coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username),coalesce(nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=u.id),''),nullif(u.nickname,''),u.username),
               CASE WHEN m.id IS NOT NULL THEN )SQL" +
                     snippet("2") + R"SQL( END,
               a.media_type
        FROM message_bookmarks b
        LEFT JOIN messages hot ON hot.id=b.message_id AND hot.deleted=0
        LEFT JOIN conversation_members own ON own.conversation_id=hot.conversation_id AND own.user_id=?1 AND hot.id>own.visible_after
        LEFT JOIN readable_messages m ON m.id=hot.id AND own.user_id IS NOT NULL
        LEFT JOIN conversations c ON c.id=m.conversation_id
        LEFT JOIN users u ON u.id=m.sender_id
        LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        LEFT JOIN message_attachments ref ON ref.message_id=m.id
        LEFT JOIN files a ON a.object_key=ref.object_key
        WHERE b.user_id=?1 AND b.id<=coalesce(?3-1,9223372036854775807)
          AND (?2='' OR (m.id IS NOT NULL AND )SQL" +
                     matches("2") + R"SQL())
        ORDER BY b.id DESC LIMIT ?4
    )SQL";
    auto page = db.prepare(sql, user, query, before, static_cast<std::int64_t>(kPageSize + 1));
    if (!page)
    {
        return std::unexpected(std::move(page.error()));
    }
    chat::bookmark_page result;
    for (;;)
    {
        auto row = page->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            return result;
        }
        if (result.bookmarks.size() == kPageSize)
        {
            result.next_before = result.bookmarks.back().id;
            return result;
        }
        chat::bookmarked_message item{.id = page->column_int64(0),
                                      .message = page->column_int64(1),
                                      .created_at = page->column_int64(2),
                                      .source = {},
                                      .attachment_type = std::string(page->column_text(9))};
        if (!page->column_is_null(3))
        {
            item.source = chat::message_search_hit{page->column_int64(3),
                                                   item.message,
                                                   page->column_int64(4),
                                                   page->column_int64(5),
                                                   std::string(page->column_text(6)),
                                                   std::string(page->column_text(7)),
                                                   std::string(page->column_text(8))};
        }
        result.bookmarks.push_back(std::move(item));
    }
}
