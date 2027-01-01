#include "message_history.hpp"
#include "poll_store.hpp"

#include <algorithm>
#include <optional>
#include <ranges>
#include <span>
#include <string>
#include <utility>

#include "timestamp.hpp"

namespace
{
constexpr std::size_t kPageSize = 50;
constexpr std::int64_t kMaxMessageChanges = 100;
constexpr std::size_t kMaxSearchTokens = 64;
constexpr std::int64_t kMaxSearchScopes = 200;

std::string_view category_predicate(chat::message_category kind)
{
    using enum chat::message_category;
    switch (kind)
    {
        case kImages:
            return " AND instr(a.media_type,'image/')=1";
        case kFiles:
            return " AND a.object_key IS NOT NULL AND instr(a.media_type,'image/')<>1 AND a.duration_ms IS NULL";
        case kLinks:
            return " AND (m.body LIKE '%http://%' OR m.body LIKE '%https://%')";
        case kAll:
            return "";
    }
    return "";
}

constexpr std::string_view kMessageSelect = R"SQL(
    SELECT m.id,m.sender_id,u.username,u.avatar_revision,avatar.user_id IS NOT NULL,
           m.body,m.created_at,m.edited_at,m.deleted,m.reaction_revision,m.client_id,
           r.id,r.sender_id,author.username,substr(r.body,1,160),r.edited_at,r.deleted,
           a.filename,a.media_type,a.size,a.object_key,coalesce(nullif(origin.nickname,''),origin.username),u.nickname,author.nickname,origin.id,m.markdown,m.mention_all,m.content,m.caption,
           a.duration_ms,lower(hex(a.waveform)),m.revision
)SQL";

constexpr std::string_view kMessageJoins = R"SQL(
    CROSS JOIN users u ON u.id=m.sender_id
    CROSS JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
    LEFT JOIN users origin ON origin.id=m.original_sender AND m.deleted=0
    LEFT JOIN user_avatars avatar ON avatar.user_id=u.id
    LEFT JOIN readable_messages r ON r.id=m.reply_to_id AND r.id>own.visible_after
    LEFT JOIN users author ON author.id=r.sender_id
)SQL";

std::string message_query(std::string_view source = "readable_messages m")
{
    return std::string(kMessageSelect) + "FROM " + std::string(source) + std::string(kMessageJoins) +
           "LEFT JOIN message_attachments ref ON ref.message_id=m.id AND m.deleted=0 LEFT JOIN files a ON a.object_key=ref.object_key ";
}

std::string attachment_query()
{
    return std::string(kMessageSelect) + "FROM message_attachments ref CROSS JOIN readable_messages m ON m.id=ref.message_id" +
           std::string(kMessageJoins) + "JOIN files a ON a.object_key=ref.object_key ";
}

std::optional<std::string_view> attachment_kind(std::optional<chat::message_category> category)
{
    using enum chat::message_category;
    if (category == kImages)
    {
        return "image";
    }
    if (category == kFiles)
    {
        return "file";
    }
    return std::nullopt;
}

enum class page_direction
{
    kOlder,
    kNewer,
    kFrom
};

std::string page_range(std::string_view column, page_direction direction)
{
    auto const c = std::string(column);
    switch (direction)
    {
        case page_direction::kOlder:
            return c + ">?7 AND " + c + "<=coalesce(?3-1,9223372036854775807) ORDER BY " + c + " DESC";
        case page_direction::kNewer:
            return c + ">max(?3,?7) ORDER BY " + c + " ASC";
        case page_direction::kFrom:
            return c + ">max(?3-1,?7) ORDER BY " + c + " ASC";
    }
    return {};
}

constexpr std::string_view kIndexedMessages = "message_index CROSS JOIN readable_messages m ON m.id=message_index.rowid";

std::expected<std::string, sqlite_error> index_expression(sqlite_database& db, std::string_view text, std::span<std::int64_t const> conversations)
{
    if (text.empty())
    {
        return std::string{};
    }
    auto tokens = query_row(
        db, "SELECT chat_search_tokens(?1)", [](sqlite_statement const& row) { return std::string(row.column_text(0)); }, text);
    if (!tokens)
    {
        return std::unexpected(std::move(tokens.error()));
    }
    std::string expression;
    for (auto const token : std::views::split(**tokens, ' ') | std::views::take(kMaxSearchTokens))
    {
        expression += expression.empty() ? "\"" : " AND \"";
        expression.append(std::string_view(token)).push_back('"');
    }
    if (expression.empty() || conversations.empty())
    {
        return expression;
    }
    std::string_view separator = " AND (\"c";
    for (auto const conversation : conversations)
    {
        expression.append(separator).append(std::to_string(conversation)).push_back('"');
        separator = " OR \"c";
    }
    expression.push_back(')');
    return expression;
}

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

std::expected<void, sqlite_error> populate_interactions(sqlite_database& db, std::span<stored_message> messages, std::int64_t viewer)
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
    auto reactions = for_each_row(
        db,
        R"SQL(
        SELECT r.message_id,r.emoji,r.user_id
        FROM json_each(?1) page JOIN message_reactions r ON r.message_id=page.value
        ORDER BY r.message_id,r.emoji,r.user_id
    )SQL",
        [&](sqlite_statement const& row)
        {
            auto& message = *std::ranges::lower_bound(messages, row.column_int64(0), {}, &chat::message::id);
            auto const emoji = row.column_text(1);
            if (message.reactions.empty() || message.reactions.back().emoji != emoji)
            {
                message.reactions.push_back({std::string(emoji), {}});
            }
            message.reactions.back().users.push_back(row.column_int64(2));
        },
        ids);
    if (!reactions)
    {
        return reactions;
    }
    return for_each_row(
        db,
        R"SQL(
        SELECT mention.message_id,u.id,u.username
        FROM json_each(?1) page JOIN message_mentions mention ON mention.message_id=page.value
        JOIN users u ON u.id=mention.user_id
        ORDER BY mention.message_id,u.id
    )SQL",
        [&](sqlite_statement const& row)
        {
            auto& message = *std::ranges::lower_bound(messages, row.column_int64(0), {}, &chat::message::id);
            message.mentions.push_back({row.column_int64(1), std::string(row.column_text(2))});
        },
        ids);
}

stored_message read_message_row(sqlite_statement const& row, std::int64_t user, std::int64_t conversation)
{
    stored_message message;
    message.revision = row.column_int64(31);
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
        if (!row.column_is_null(29))
        {
            message.attachment->voice = chat::voice_info{row.column_int64(29), std::string(row.column_text(30))};
        }
        message.caption = row.column_text(28);
    }
    return message;
}

std::expected<std::optional<std::string>, sqlite_error> read_changed_ids(
    sqlite_database& db, std::int64_t conversation, std::int64_t since, message_page const& page)
{
    if (since == 0 || since > page.revision)
    {
        return std::nullopt;
    }
    return query_row(
               db,
               R"SQL(
        SELECT json_group_array(id),count(*) FROM (
            SELECT id FROM messages INDEXED BY messages_revision
            WHERE conversation_id=?1 AND revision>?2 AND revision>0 AND id>?3 LIMIT ?4)
    )SQL",
               [](sqlite_statement const& row)
               { return row.column_int64(1) > kMaxMessageChanges ? std::nullopt : std::optional(std::string(row.column_text(0))); },
               conversation,
               since,
               page.visible_after,
               kMaxMessageChanges + 1)
        .transform([](auto ids) { return std::move(ids).value_or(std::nullopt); });
}
}

std::expected<std::optional<message_page>, sqlite_error> read_message_history(sqlite_database& db, std::int64_t user, message_page_query const& query)
{
    auto snapshot = sqlite_transaction::begin_read(db);
    if (!snapshot)
    {
        return std::unexpected(std::move(snapshot.error()));
    }
    auto const conversation = query.conversation;
    auto around = query.around;
    message_page result;
    auto readers = for_each_row(
        db,
        R"SQL(
            SELECT m.user_id,CASE WHEN m.last_read_message_id>own.visible_after THEN m.last_read_message_id ELSE 0 END,own.visible_after,(own.hidden_at>=c.activity)
            FROM conversation_members own JOIN conversation_members m ON m.conversation_id=own.conversation_id
            JOIN conversations c ON c.id=own.conversation_id
            WHERE own.conversation_id=?1 AND own.user_id=?2 AND (c.kind<>'channel' OR m.user_id=own.user_id)
              AND (?3 IS NULL OR (?3>own.visible_after AND EXISTS(
                  SELECT 1 FROM messages WHERE id=?3 AND conversation_id=?1 AND deleted=0)))
            ORDER BY m.user_id
        )SQL",
        [&result](sqlite_statement const& row)
        {
            result.visible_after = row.column_int64(2);
            result.hidden = row.column_int64(3) != 0;
            result.read_positions.push_back({row.column_int64(0), row.column_int64(1)});
        },
        conversation,
        user,
        around);
    if (!readers)
    {
        return std::unexpected(std::move(readers.error()));
    }
    if (result.read_positions.empty())
    {
        return std::nullopt;
    }

    if (query.capture_unread)
    {
        auto const own = std::ranges::find(result.read_positions, user, &chat::read_position::user);
        auto unread = query_row(
            db,
            "SELECT id FROM messages WHERE conversation_id=?1 AND id>?2 AND deleted=0 AND sender_id<>?3 ORDER BY id LIMIT 1",
            [](sqlite_statement const& row) { return row.column_int64(0); },
            conversation,
            std::max(own->message, result.visible_after),
            user);
        if (!unread)
        {
            return std::unexpected(std::move(unread.error()));
        }
        if (*unread)
        {
            result.first_unread = **unread;
            if (!query.since)
            {
                around = result.first_unread;
            }
        }
    }

    std::optional<std::string> changed;
    if (query.since)
    {
        auto revision = query_row(db, "SELECT revision FROM sync_state", [](sqlite_statement const& row) { return row.column_int64(0); });
        if (!revision)
        {
            return std::unexpected(std::move(revision.error()));
        }
        result.revision = revision->value_or(0);
        auto ids = read_changed_ids(db, conversation, *query.since, result);
        if (!ids)
        {
            return std::unexpected(std::move(ids.error()));
        }
        changed = std::move(*ids);
        result.reset = !changed;
    }

    auto const kind = attachment_kind(query.category);
    auto const indexed = kind ? std::expected<std::string, sqlite_error>{} : index_expression(db, query.search, std::span(&conversation, 1));
    if (!indexed)
    {
        return std::unexpected(indexed.error());
    }
    auto const add_message = [&](sqlite_statement const& row) { result.messages.push_back(read_message_row(row, user, conversation)); };
    auto read_page = [&](page_direction direction, std::optional<std::int64_t> cursor, std::size_t limit) -> std::expected<bool, sqlite_error>
    {
        auto sql = kind ? attachment_query() : indexed->empty() ? message_query() : message_query(kIndexedMessages);
        sql += "WHERE m.conversation_id=?2 AND (?5='' OR (m.deleted=0 AND " + matches("5") + "))";
        sql += indexed->empty() ? " AND ?6=''" : " AND message_index MATCH ?6";
        if (kind)
        {
            sql += " AND m.deleted=0 AND ref.conversation_id=?2 AND ref.kind='" + std::string(*kind) + "'";
        }
        else if (query.category)
        {
            sql += " AND m.deleted=0";
            sql += category_predicate(*query.category);
        }
        sql += " AND ";
        sql += page_range(kind ? "ref.message_id" : indexed->empty() ? "m.id" : "message_index.rowid", direction);
        sql += " LIMIT ?4";
        std::size_t count = 0;
        return for_each_row(
                   db,
                   sql,
                   [&](sqlite_statement const& row)
                   {
                       if (count++ < limit)
                       {
                           add_message(row);
                       }
                   },
                   user,
                   conversation,
                   cursor,
                   static_cast<std::int64_t>(limit + 1),
                   query.search,
                   *indexed,
                   result.visible_after)
            .transform([&] { return count > limit; });
    };
    if (changed)
    {
        auto const sql = message_query() + "WHERE m.conversation_id=?2 AND m.id IN (SELECT value FROM json_each(?3)) ORDER BY m.id";
        if (auto read = for_each_row(db, sql, add_message, user, conversation, *changed); !read)
        {
            return std::unexpected(std::move(read.error()));
        }
    }
    else
    {
        auto more = read_page(query.after ? page_direction::kNewer : page_direction::kOlder,
                              around ? around : (query.after ? query.after : query.before),
                              around ? 20 : query.limit);
        if (!more)
        {
            return std::unexpected(std::move(more.error()));
        }
        result.has_more = *more;
        result.has_newer = query.after.has_value() && *more;
        if (!query.after)
        {
            std::ranges::reverse(result.messages);
        }
    }
    if (around)
    {
        auto newer = read_page(page_direction::kFrom, *around, 21);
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

std::expected<std::optional<stored_message>, sqlite_error> read_message(sqlite_database& db,
                                                                        std::int64_t user,
                                                                        std::int64_t conversation,
                                                                        std::int64_t message)
{
    auto query = message_query();
    query += "WHERE m.conversation_id=?2 AND m.id=?3";
    auto result =
        query_row(db, query, [&](sqlite_statement const& row) { return read_message_row(row, user, conversation); }, user, conversation, message);
    if (!result || !*result)
    {
        return result;
    }
    if (auto populated = populate_interactions(db, std::span(&**result, 1), user); !populated)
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
    auto const read_change = [](bool changed)
    { return [changed](sqlite_statement const& row) { return read_position_change{row.column_int64(0), changed, row.column_int64(1) != 0}; }; };
    auto change = query_row(db,
                            R"SQL(
        UPDATE conversation_members SET last_read_message_id=?3
        WHERE conversation_id=?1 AND user_id=?2 AND last_read_message_id<?3
          AND ?3>visible_after AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND id=?3)
        RETURNING last_read_message_id,(SELECT kind='channel' FROM conversations WHERE id=?1)
    )SQL",
                            read_change(true),
                            conversation,
                            user,
                            message);
    if (change && !*change)
    {
        change = query_row(db,
                           R"SQL(
            SELECT last_read_message_id,(SELECT kind='channel' FROM conversations WHERE id=?1) FROM conversation_members
            WHERE conversation_id=?1 AND user_id=?2
              AND ?3>visible_after AND EXISTS(SELECT 1 FROM messages WHERE conversation_id=?1 AND id=?3)
        )SQL",
                           read_change(false),
                           conversation,
                           user,
                           message);
    }
    if (!change || !*change)
    {
        return change;
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return change;
}

std::expected<std::vector<chat::message_search_scope>, sqlite_error> read_message_search_scopes(sqlite_database& db, std::int64_t user)
{
    return query_rows(
        db,
        R"SQL(
        SELECT c.id,coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username)
        FROM conversation_members own JOIN conversations c ON c.id=own.conversation_id
        LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        WHERE own.user_id=?1 ORDER BY c.activity DESC,c.id DESC
    )SQL",
        [](sqlite_statement const& row) { return chat::message_search_scope{row.column_int64(0), std::string(row.column_text(1))}; },
        user);
}

namespace
{

enum class search_source
{
    kIndex,
    kRecent,
    kConversations
};

std::string global_search_query(chat::message_search_filter const& filter, search_source source)
{
    auto const column = std::string(source == search_source::kIndex ? "message_index.rowid" : "m.id");
    std::string sql = "WITH hits AS MATERIALIZED (SELECT m.id FROM ";
    if (filter.mentions_me)
    {
        sql += R"SQL((SELECT message_id FROM message_mentions WHERE user_id=?1 AND message_id<=coalesce(?3-1,9223372036854775807)
            UNION SELECT id FROM messages WHERE mention_all AND deleted=0 AND sender_id<>?1 AND id<=coalesce(?3-1,9223372036854775807)) mention CROSS JOIN readable_messages m ON m.id=mention.message_id
            CROSS JOIN conversation_members own ON own.conversation_id=m.conversation_id)SQL";
    }
    else if (source == search_source::kIndex)
    {
        sql += std::string(kIndexedMessages) + " CROSS JOIN conversation_members own ON own.conversation_id=m.conversation_id";
    }
    else if (source == search_source::kRecent)
    {
        sql += "readable_messages m CROSS JOIN conversation_members own ON own.conversation_id=m.conversation_id";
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
    sql += " WHERE own.user_id=?1 AND " + column + "<=coalesce(?3-1,9223372036854775807)";
    sql += source == search_source::kIndex ? " AND message_index MATCH ?10" : " AND ?10=''";
    sql += R"SQL(
              AND m.deleted=0
              AND (?6 IS NULL OR m.sender_id=?6)
              AND (?7 IS NULL OR m.created_at>=?7)
              AND (?8 IS NULL OR m.created_at<?8)
    )SQL";
    sql += source == search_source::kConversations ? " AND m.id>max(own.visible_after,?9)" : " AND " + column + ">?9 AND m.id>own.visible_after";
    if (filter.conversation)
    {
        sql += " AND own.conversation_id=?5";
    }
    sql += " AND CASE WHEN m.id>own.visible_after THEN 1";
    if (!filter.query.empty())
    {
        sql += " AND " + matches("2");
    }
    sql += category_predicate(filter.category);
    sql += " ELSE 0 END";
    sql += filter.mentions_me ? " ORDER BY mention.message_id DESC LIMIT ?4)" : " ORDER BY " + column + " DESC LIMIT ?4)";
    sql += R"SQL(
        SELECT c.id,m.id,m.sender_id,m.created_at,coalesce(c.title,nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=peer.id),''),nullif(peer.nickname,''),peer.username),coalesce(nullif((SELECT remark FROM contacts WHERE owner_id=?1 AND contact_id=u.id),''),nullif(u.nickname,''),u.username),
               )SQL";
    sql += snippet("2");
    sql += R"SQL(
        FROM hits JOIN readable_messages m ON m.id=hits.id JOIN conversations c ON c.id=m.conversation_id
        JOIN users u ON u.id=m.sender_id LEFT JOIN users peer ON peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        ORDER BY m.id DESC
    )SQL";
    return sql;
}

std::expected<std::string, sqlite_error> global_index_expression(sqlite_database& db, std::int64_t user, chat::message_search_filter const& filter)
{
    if (filter.mentions_me || filter.query.empty())
    {
        return std::string{};
    }
    if (filter.conversation)
    {
        return index_expression(db, filter.query, std::span(&*filter.conversation, 1));
    }
    auto conversations = query_rows(
        db,
        "SELECT conversation_id FROM conversation_members WHERE user_id=?1 LIMIT ?2",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        user,
        kMaxSearchScopes + 1);
    if (!conversations)
    {
        return std::unexpected(std::move(conversations.error()));
    }
    if (std::ssize(*conversations) > kMaxSearchScopes)
    {
        conversations->clear();
    }
    return index_expression(db, filter.query, *conversations);
}

std::expected<std::int64_t, sqlite_error> recent_messages_floor(sqlite_database& db, std::optional<std::int64_t> before)
{
    constexpr std::int64_t kRecentMessages = 512;
    return query_row(
               db,
               "SELECT max(0,coalesce(max(id),0)-?2) FROM messages WHERE id<=coalesce(?1-1,9223372036854775807)",
               [](sqlite_statement const& row) { return row.column_int64(0); },
               before,
               kRecentMessages)
        .transform([](auto floor) { return floor.value_or(0); });
}

}

std::expected<chat::message_search_page, sqlite_error> search_all_messages(sqlite_database& db,
                                                                           std::int64_t user,
                                                                           chat::message_search_filter const& filter,
                                                                           std::optional<std::int64_t> before)
{
    auto snapshot = sqlite_transaction::begin_read(db);
    if (!snapshot)
    {
        return std::unexpected(snapshot.error());
    }
    chat::message_search_page result;
    auto const collect = [&](search_source source, std::optional<std::int64_t> end, std::int64_t floor, std::string const& candidates = {})
    {
        return for_each_row(
                   db,
                   global_search_query(filter, source),
                   [&result](sqlite_statement const& row)
                   {
                       if (result.messages.size() == kPageSize)
                       {
                           result.next_before = result.messages.back().id;
                           return;
                       }
                       result.messages.push_back({
                           .conversation = row.column_int64(0),
                           .id = row.column_int64(1),
                           .from = row.column_int64(2),
                           .timestamp = row.column_int64(3),
                           .title = std::string(row.column_text(4)),
                           .username = std::string(row.column_text(5)),
                           .snippet = std::string(row.column_text(6)),
                       });
                   },
                   user,
                   filter.query,
                   end,
                   static_cast<std::int64_t>(kPageSize + 1 - result.messages.size()),
                   filter.conversation,
                   filter.sender,
                   filter.start,
                   filter.end,
                   floor,
                   candidates);
    };
    if (!filter.conversation && !filter.mentions_me)
    {
        auto const floor = recent_messages_floor(db, before);
        if (!floor)
        {
            return std::unexpected(floor.error());
        }
        if (auto recent = collect(search_source::kRecent, before, *floor); !recent)
        {
            return std::unexpected(recent.error());
        }
        if (result.next_before || *floor == 0)
        {
            return result;
        }
        before = *floor + 1;
    }
    auto const indexed = global_index_expression(db, user, filter);
    if (!indexed)
    {
        return std::unexpected(indexed.error());
    }
    auto const source = indexed->empty() ? search_source::kConversations : search_source::kIndex;
    return collect(source, before, 0, *indexed).transform([&result] { return std::move(result); });
}

std::expected<std::optional<bool>, sqlite_error> set_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message, bool bookmarked)
{
    auto const known = [](bool value) { return std::optional(value); };
    if (!bookmarked)
    {
        return row_exists(db, "DELETE FROM message_bookmarks WHERE user_id=?1 AND message_id=?2 RETURNING id", user, message).transform(known);
    }
    auto added = row_exists(db,
                            R"SQL(
        INSERT INTO message_bookmarks(user_id,message_id,created_at)
        SELECT ?1,m.id,?3 FROM messages m
        JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=?1 AND m.id>own.visible_after
        WHERE m.id=?2 AND m.deleted=0
        ON CONFLICT(user_id,message_id) DO NOTHING RETURNING id
    )SQL",
                            user,
                            message,
                            epoch_milliseconds());
    if (!added || *added)
    {
        return added.transform(known);
    }
    return row_exists(db,
                      R"SQL(
        SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
        WHERE own.user_id=?1 AND m.id=?2 AND m.id>own.visible_after AND m.deleted=0
    )SQL",
                      user,
                      message)
        .transform([](bool allowed) -> std::optional<bool> { return allowed ? std::optional(false) : std::nullopt; });
}

std::expected<bool, sqlite_error> has_message_bookmark(sqlite_database& db, std::int64_t user, std::int64_t message)
{
    return row_exists(db, "SELECT 1 FROM message_bookmarks WHERE user_id=?1 AND message_id=?2", user, message);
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
    chat::bookmark_page result;
    return for_each_row(
               db,
               sql,
               [&result](sqlite_statement const& row)
               {
                   if (result.bookmarks.size() == kPageSize)
                   {
                       result.next_before = result.bookmarks.back().id;
                       return;
                   }
                   chat::bookmarked_message item{.id = row.column_int64(0),
                                                 .message = row.column_int64(1),
                                                 .created_at = row.column_int64(2),
                                                 .source = {},
                                                 .attachment_type = std::string(row.column_text(9))};
                   if (!row.column_is_null(3))
                   {
                       item.source = chat::message_search_hit{row.column_int64(3),
                                                              item.message,
                                                              row.column_int64(4),
                                                              row.column_int64(5),
                                                              std::string(row.column_text(6)),
                                                              std::string(row.column_text(7)),
                                                              std::string(row.column_text(8))};
                   }
                   result.bookmarks.push_back(std::move(item));
               },
               user,
               query,
               before,
               static_cast<std::int64_t>(kPageSize + 1))
        .transform([&result] { return std::move(result); });
}
