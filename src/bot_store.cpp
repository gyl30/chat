#include "bot_store.hpp"

#include <sqlite3.h>

#include "conversation_store.hpp"
#include "login_session_store.hpp"
#include "timestamp.hpp"

namespace
{
bot_info read_info(sqlite_statement const& row)
{
    return {row.column_int64(0), row.column_int64(1), std::string(row.column_text(2)), std::string(row.column_text(3)),
            row.column_int64(4) != 0, row.column_int64(5) != 0, row.column_int64(6) != 0};
}

constexpr std::string_view kBots = R"SQL(
    SELECT b.user_id,b.conversation_id,u.nickname,u.signature,b.can_receive,b.can_upload,k.id,b.owner_id,u.username
    FROM bots b JOIN users u ON u.id=b.user_id JOIN users owner ON owner.id=b.owner_id
    LEFT JOIN channel_publish_keys k ON k.conversation=b.conversation_id AND k.owner=b.user_id
    WHERE u.deleted_at IS NULL AND owner.deleted_at IS NULL
)SQL";

std::expected<bot_change, sqlite_error> issue(sqlite_database& db, sqlite_transaction& tx, bot_info bot)
{
    auto secret = new_login_token();
    if (!secret)
        return std::unexpected(sqlite_error{SQLITE_ERROR, "Bot token generation failed"});
    auto token = "chat_pub_" + *secret;
    if (auto error = db.exec("INSERT INTO channel_publish_keys(conversation,owner,name,digest,created_at) VALUES(?,?,'bot',?,?)",
                             bot.conversation, bot.id, login_digest(token), epoch_milliseconds()); error)
        return std::unexpected(error);
    if (auto error = tx.commit(); error)
        return std::unexpected(error);
    bot.active = true;
    return issued_bot{std::move(bot), std::move(token)};
}
}

std::expected<std::vector<bot_info>, sqlite_error> list_bots(sqlite_database& db, std::int64_t owner)
{
    static auto const sql = std::string(kBots) + " AND b.owner_id=? ORDER BY b.user_id DESC";
    return query_rows(db, sql, read_info, owner);
}

std::expected<bot_change, sqlite_error> manage_bot(sqlite_database& db, std::int64_t owner, bot_options const& options)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
        return std::unexpected(tx.error());
    if (auto error = db.exec(R"SQL(
        INSERT INTO users(username,nickname,signature,password_hash)
        SELECT 'bot@'||lower(hex(randomblob(16))),?1,?2,replace(hex(zeroblob(30)),'0','!')
        WHERE (SELECT count(*) FROM bots WHERE owner_id=?3)<32
    )SQL", options.name, options.description, owner); error)
        return std::unexpected(error);
    if (!db.changes())
        return std::monostate{};
    auto bot = db.last_insert_rowid();
    auto now = epoch_milliseconds();
    if (auto error = db.exec("INSERT INTO contacts(owner_id,contact_id,created_at) VALUES(?1,?2,?3),(?2,?1,?3)", owner, bot, now); error)
        return std::unexpected(error);
    auto opened = open_direct(db, owner, bot);
    if (!opened)
        return std::unexpected(opened.error());
    auto const* conversation = std::get_if<std::int64_t>(&*opened);
    if (!conversation)
        return std::monostate{};
    if (auto error = db.exec("INSERT INTO bots(user_id,owner_id,conversation_id,can_receive,can_upload,created_at) VALUES(?,?,?,?,?,?)",
                             bot, owner, *conversation, int(options.can_receive), int(options.can_upload), now); error)
        return std::unexpected(error);
    return issue(db, *tx, {bot, *conversation, options.name, options.description, options.can_receive, options.can_upload, false});
}

std::expected<bot_change, sqlite_error> manage_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot, bool revoke)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
        return std::unexpected(tx.error());
    static auto const sql = std::string(kBots) + " AND b.owner_id=? AND b.user_id=?";
    auto found = query_row(db, sql, read_info, owner, bot);
    if (!found)
        return std::unexpected(found.error());
    if (!*found)
        return std::monostate{};
    if (auto error = db.exec("DELETE FROM channel_publish_keys WHERE owner=? AND conversation=?", bot, (**found).conversation); error)
        return std::unexpected(error);
    if (!revoke)
        return issue(db, *tx, std::move(**found));
    if (auto error = tx->commit(); error)
        return std::unexpected(error);
    return (**found).active;
}

std::expected<std::optional<bot_identity>, sqlite_error> lookup_bot(sqlite_database& db, std::string_view digest)
{
    static auto const sql = std::string(kBots) + " AND k.digest=?";
    return query_row(db, sql, [](sqlite_statement const& row)
    {
        return bot_identity{read_info(row), row.column_int64(7), row.column_int64(6), std::string(row.column_text(8))};
    }, digest);
}

std::expected<bot_query_result, sqlite_error> read_bot(sqlite_database& db, std::string_view digest, std::optional<std::int64_t> offset)
{
    auto tx = sqlite_transaction::begin_read(db);
    if (!tx)
        return std::unexpected(tx.error());
    auto found = lookup_bot(db, digest);
    if (!found)
        return std::unexpected(found.error());
    if (!*found)
        return 401;
    auto& identity = **found;
    if (!offset)
        return bot_profile{true, std::move(identity.bot)};
    if (!identity.bot.can_receive)
        return 403;
    auto updates = query_rows(db, R"SQL(
        SELECT m.id,m.body,m.created_at,m.reply_to_id FROM readable_messages m
        WHERE m.conversation_id=?1 AND m.sender_id=?2 AND m.id>=?3 AND m.content='message' AND NOT m.deleted
          AND NOT EXISTS(SELECT 1 FROM message_attachments WHERE message_id=m.id)
        ORDER BY m.id LIMIT 50
    )SQL", [](sqlite_statement const& row)
    {
        auto const id = row.column_int64(0);
        auto const reply = row.column_int64(3);
        return bot_update{id, {id, std::string(row.column_text(1)), row.column_int64(2), reply ? std::optional(reply) : std::nullopt}};
    }, identity.bot.conversation, identity.owner, *offset);
    if (!updates)
        return std::unexpected(updates.error());
    return bot_updates{true, std::move(*updates)};
}
