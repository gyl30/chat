#include "user_store.hpp"
#include "bot_store.hpp"

#include <utility>

#include <sqlite3.h>
#include <chat/avatar.hpp>

#include "timestamp.hpp"
#include "conversation_store.hpp"

std::expected<std::optional<std::int64_t>, sqlite_error> register_account(sqlite_database& db,
                                                                          std::string_view username,
                                                                          std::string_view password_hash)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    if (auto error = db.exec(R"SQL(
        INSERT INTO users(username,password_hash) VALUES(?1,?2)
        ON CONFLICT(username) DO NOTHING
    )SQL",
                             username,
                             password_hash);
        error)
    {
        return std::unexpected(std::move(error));
    }
    if (db.changes() == 0)
    {
        return std::nullopt;
    }
    auto const id = db.last_insert_rowid();
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return id;
}

std::expected<std::optional<account_credentials>, sqlite_error> find_account(sqlite_database& db, std::string_view username)
{
    return query_row(
        db,
        R"SQL(
        SELECT u.id,u.username,u.password_hash,u.avatar_revision,a.user_id IS NOT NULL,u.nickname
        FROM users u LEFT JOIN user_avatars a ON a.user_id=u.id WHERE u.username=?1 AND u.deleted_at IS NULL
          AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=u.id)
    )SQL",
        [](sqlite_statement const& row)
        {
            return account_credentials{{row.column_int64(0),
                                        std::string(row.column_text(1)),
                                        {row.column_int64(3), row.column_int64(4) != 0},
                                        std::string(row.column_text(5))},
                                       std::string(row.column_text(2))};
        },
        username);
}

std::expected<std::vector<chat::user>, sqlite_error> search_accounts(sqlite_database& db, std::int64_t user, std::string_view prefix)
{
    return query_rows(
        db,
        R"SQL(
        SELECT u.id,u.username,u.avatar_revision,a.user_id IS NOT NULL,u.nickname
        FROM users u LEFT JOIN user_avatars a ON a.user_id=u.id WHERE u.id<>?1 AND u.deleted_at IS NULL
          AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=u.id)
          AND (instr(chat_lower(u.username),chat_lower(?2))=1 OR instr(chat_lower(u.nickname),chat_lower(?2))>0)
        ORDER BY (u.username=?2) DESC,u.username COLLATE chat_natural,u.id LIMIT 20
    )SQL",
        [](sqlite_statement const& row)
        {
            return chat::user{row.column_int64(0),
                              std::string(row.column_text(1)),
                              {row.column_int64(2), row.column_int64(3) != 0},
                              std::string(row.column_text(4))};
        },
        user,
        prefix);
}

std::expected<std::optional<avatar_chunk>, sqlite_error> read_avatar_chunk(
    sqlite_database& db, std::int64_t target_user, std::int64_t group, std::int64_t viewer, std::int64_t revision, std::int64_t offset)
{
    auto constexpr kChunkSize = static_cast<std::int64_t>(chat::kAvatarChunkSize);
    auto source = group ? R"SQL(FROM conversations u JOIN conversation_members m ON m.conversation_id=u.id AND m.user_id=?5
            LEFT JOIN group_avatars a ON a.conversation_id=u.id WHERE u.kind='group' AND u.id=?1)SQL"
                        : "FROM users u LEFT JOIN user_avatars a ON a.user_id=u.id WHERE u.id=?1 "
                          "AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?1 AND owner_id<>?5 "
                          "AND NOT EXISTS(SELECT 1 FROM bot_bindings b JOIN conversation_members m ON m.conversation_id=b.conversation_id "
                          "JOIN conversations c ON c.id=b.conversation_id WHERE c.kind='group' AND b.bot_id=?1 AND m.user_id=?5))";
    auto sql = std::string(R"SQL(SELECT u.avatar_revision,a.size IS NOT NULL,a.size,a.media_type,
            CASE WHEN u.avatar_revision=?2 AND ?3<a.size THEN substr(a.data,?3+1,?4) END )SQL") +
               source + " AND (u.avatar_revision<>?2 OR ?3<=coalesce(a.size,0))";
    auto read = [revision, offset](sqlite_statement const& row)
    {
        avatar_chunk result;
        result.state = {row.column_int64(0), row.column_int64(1) != 0};
        if (!result.state.present || result.state.revision != revision)
        {
            return result;
        }
        result.offset = offset;
        result.size = row.column_int64(2);
        result.media_type = row.column_text(3);
        auto const data = row.column_blob(4);
        if (!data.empty())
        {
            result.bytes.assign(reinterpret_cast<char const*>(data.data()), data.size());
        }
        result.has_more = result.size - result.offset > kChunkSize;
        return result;
    };
    return query_row(db, sql, read, group ? group : target_user, revision, offset, kChunkSize, viewer);
}

std::expected<std::optional<avatar_change>, sqlite_error> write_avatar(
    sqlite_database& db, std::int64_t user, std::int64_t group, std::string_view media, std::string_view bytes, std::int64_t bot)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    if (group)
    {
        auto role = read_group_role(db, group, user);
        if (!role)
        {
            return std::unexpected(role.error());
        }
        if (!*role || **role == chat::member_role::kMember)
        {
            return std::nullopt;
        }
    }
    if (bot)
    {
        auto allowed = owns_bot(db, user, bot);
        if (!allowed)
            return std::unexpected(allowed.error());
        if (!*allowed || group)
            return std::nullopt;
        user = bot;
    }
    auto const id = group ? group : user;
    std::string const table = group ? "group_avatars" : "user_avatars";
    std::string const key = group ? "conversation_id" : "user_id";
    auto err =
        bytes.empty()
            ? db.exec("DELETE FROM " + table + " WHERE " + key + "=?1", id)
            : db.exec("INSERT INTO " + table + "(" + key + ",media_type,size,data,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(" + key +
                          ") DO UPDATE SET media_type=excluded.media_type,size=excluded.size,data=excluded.data,updated_at=excluded.updated_at",
                      id,
                      media,
                      static_cast<std::int64_t>(bytes.size()),
                      std::as_bytes(std::span(bytes.data(), bytes.size())),
                      epoch_milliseconds());
    if (err)
    {
        return std::unexpected(err);
    }
    bool const changed = db.changes() != 0;
    std::string const parent = group ? "conversations" : "users";
    auto revision = query_row(
        db,
        changed ? "UPDATE " + parent + " SET avatar_revision=avatar_revision+1 WHERE id=?1 RETURNING avatar_revision"
                : "SELECT avatar_revision FROM " + parent + " WHERE id=?1",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        id);
    if (!revision)
    {
        return std::unexpected(revision.error());
    }
    if (!*revision)
    {
        return std::nullopt;
    }
    avatar_change result{{**revision, !bytes.empty()}, changed};
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(error);
    }
    return result;
}

std::expected<std::vector<std::int64_t>, sqlite_error> read_avatar_recipients(sqlite_database& db, std::int64_t user)
{
    return query_rows(
        db,
        R"SQL(
        SELECT peer FROM (
            SELECT contact_id AS peer FROM contacts WHERE owner_id=?1
            UNION SELECT m.user_id
                FROM conversation_members own
                JOIN conversations c ON c.id=own.conversation_id AND c.kind='group'
                JOIN conversation_members m ON m.conversation_id=c.id
                WHERE own.user_id=?1
        ) WHERE peer<>?1 ORDER BY peer
    )SQL",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        user);
}

std::expected<std::vector<std::int64_t>, sqlite_error> read_presence_watchers(sqlite_database& db, std::int64_t user)
{
    return query_rows(
        db,
        "SELECT owner_id FROM contacts WHERE contact_id=?1 ORDER BY owner_id",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        user);
}

std::expected<std::vector<chat::presence>, sqlite_error> read_contact_presence(sqlite_database& db, std::int64_t user)
{
    return query_rows(
        db,
        "SELECT contact_id FROM contacts WHERE owner_id=?1 ORDER BY contact_id",
        [](sqlite_statement const& row) { return chat::presence{row.column_int64(0), false}; },
        user);
}

std::expected<std::optional<chat::user_profile>, sqlite_error> read_user_profile(sqlite_database& db, std::int64_t user, std::int64_t viewer)
{
    return query_row(
        db,
        R"SQL(SELECT id,username,nickname,CASE WHEN id=?2 OR
                EXISTS(SELECT 1 FROM contacts WHERE owner_id=?2 AND contact_id=?1) OR
                EXISTS(SELECT 1 FROM conversation_members own JOIN conversation_members peer USING(conversation_id)
                JOIN conversations c ON c.id=own.conversation_id WHERE own.user_id=?2 AND peer.user_id=?1 AND c.kind='group')
                THEN signature ELSE '' END FROM users WHERE id=?1
                AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?1 AND owner_id<>?2))SQL",
        [](sqlite_statement const& row)
        {
            return chat::user_profile{
                row.column_int64(0), std::string(row.column_text(1)), std::string(row.column_text(2)), std::string(row.column_text(3))};
        },
        user,
        viewer);
}

std::expected<bool, sqlite_error> write_user_profile(sqlite_database& db, std::int64_t user, std::string_view nickname, std::string_view signature)
{
    return exec_changed_unless_conflict(db, "UPDATE users SET nickname=?2, signature=?3 WHERE id=?1", user, nickname, signature);
}

std::expected<bool, sqlite_error> account_deleted(sqlite_database& db, std::int64_t user)
{
    return row_exists(db, "SELECT 1 FROM users WHERE id=?1 AND deleted_at IS NOT NULL", user);
}
