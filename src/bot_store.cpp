#include "bot_store.hpp"

#include <sqlite3.h>

#include "conversation_store.hpp"
#include "login_session_store.hpp"
#include "timestamp.hpp"
#include "server_sql.hpp"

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

std::expected<bool, sqlite_error> owns_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot)
{
    return row_exists(db, "SELECT 1 FROM bots b JOIN users u ON u.id=b.user_id WHERE b.owner_id=? AND b.user_id=? AND u.deleted_at IS NULL", owner, bot);
}

std::expected<std::optional<chat::bot_bindings>, sqlite_error> list_bot_bindings(sqlite_database& db, std::int64_t owner, std::int64_t bot)
{
    auto allowed = owns_bot(db, owner, bot);
    if (!allowed)
        return std::unexpected(allowed.error());
    if (!*allowed)
        return std::nullopt;
    auto bindings = query_rows(db, "SELECT conversation_id,alias,can_receive,can_send,can_upload,visible_after FROM bot_bindings WHERE bot_id=? ORDER BY conversation_id",
                      [](sqlite_statement const& row)
                      {
                          return chat::bot_binding{row.column_int64(0), std::string(row.column_text(1)), row.column_int64(2) != 0,
                                             row.column_int64(3) != 0, row.column_int64(4) != 0, row.column_int64(5)};
                      }, bot);
    if (!bindings)
        return std::unexpected(bindings.error());
    auto targets = query_rows(db, "SELECT conversation,title,channel FROM bot_targets WHERE bot_id=? ORDER BY conversation",
                              [](sqlite_statement const& row)
                              {
                                  return chat::bot_target{row.column_int64(0), std::string(row.column_text(1)), row.column_int64(2) != 0};
                              }, bot);
    if (!targets)
        return std::unexpected(targets.error());
    return chat::bot_bindings{std::move(*bindings), std::move(*targets)};
}

std::expected<std::optional<bot_edit_result>, sqlite_error> edit_bot(sqlite_database& db, std::int64_t owner, std::int64_t bot, bot_edit const& change)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
        return std::unexpected(tx.error());
    static auto const sql = std::string(kBots) + " AND b.owner_id=? AND b.user_id=?";
    auto found = query_row(db, sql, read_info, owner, bot);
    if (!found)
        return std::unexpected(found.error());
    if (!*found)
        return std::nullopt;
    auto const& previous = **found;
    bot_edit_result result{true, {}};
    if (auto options = std::get_if<bot_options>(&change))
    {
        if (options->name == previous.name && options->description == previous.description &&
            options->can_receive == previous.can_receive && options->can_upload == previous.can_upload)
            return bot_edit_result{false, {}};
        if (auto error = db.exec("UPDATE users SET nickname=?,signature=? WHERE id=?", options->name, options->description, bot); error)
            return std::unexpected(error);
        if (auto error = db.exec("UPDATE bots SET can_receive=?,can_upload=? WHERE user_id=?", int(options->can_receive), int(options->can_upload), bot); error)
            return std::unexpected(error);
        result.conversations.push_back(previous.conversation);
    }
    else if (auto binding = std::get_if<bot_binding_options>(&change))
    {
        if (auto error = db.exec(kBindBot, owner, bot, binding->conversation, binding->alias, int(binding->can_receive),
                                 int(binding->can_send), int(binding->can_upload)); error)
            return std::unexpected(error);
        if (!db.changes())
            return std::nullopt;
        result.conversations.push_back(binding->conversation);
    }
    else if (auto remove = std::get_if<unbind_bot>(&change))
    {
        if (auto error = db.exec("DELETE FROM bot_bindings WHERE bot_id=? AND conversation_id=?", bot, remove->conversation); error)
            return std::unexpected(error);
        if (!db.changes())
            return bot_edit_result{false, {}};
        result.conversations.push_back(remove->conversation);
    }
    else
    {
        auto rooms = query_rows(db, "SELECT conversation_id FROM bot_bindings WHERE bot_id=?",
                                [](sqlite_statement const& row){ return row.column_int64(0); }, bot);
        if (!rooms)
            return std::unexpected(rooms.error());
        result.conversations = std::move(*rooms);
        result.conversations.push_back(previous.conversation);
        if (auto error = db.exec("UPDATE users SET deleted_at=?,signature='',avatar_revision=avatar_revision+1 WHERE id=?", epoch_milliseconds(), bot); error)
            return std::unexpected(error);
    }
    if (auto error = tx->commit(); error)
        return std::unexpected(error);
    return result;
}

std::expected<bot_change, sqlite_error> manage_bot(sqlite_database& db, std::int64_t owner, bot_options const& options)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
        return std::unexpected(tx.error());
    if (auto error = db.exec(R"SQL(
        INSERT INTO users(username,nickname,signature,password_hash)
        SELECT 'bot@'||lower(hex(randomblob(16))),?1,?2,replace(hex(zeroblob(30)),'0','!')
        WHERE (SELECT count(*) FROM bots b JOIN users u ON u.id=b.user_id WHERE b.owner_id=?3 AND u.deleted_at IS NULL)<32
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

std::expected<std::vector<chat::agent_entry>, sqlite_error> agent_inbox(sqlite_database& db, std::int64_t owner)
{
    return query_rows(db, "SELECT bot_id,conversation,name,seen,online,task,session,phase FROM agent_inbox "
                          "WHERE owner_id=? ORDER BY bot_id,task DESC",
                      [](sqlite_statement const& row)
                      {
                          return chat::agent_entry{row.column_int64(0), row.column_int64(1), std::string(row.column_text(2)),
                                                   row.column_int64(3), row.column_int64(4) != 0, row.column_int64(5),
                                                   std::string(row.column_text(6)), std::string(row.column_text(7))};
                      }, owner);
}

std::expected<bot_query_result, sqlite_error> read_bot(sqlite_database& db, std::string_view digest, bot_query const& query)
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
    if (!query.offset)
    {
        auto targets = query_rows(db, "SELECT conversation,title,channel,alias,can_receive,can_send,can_upload "
                                      "FROM bot_capabilities WHERE bot_id=? ORDER BY conversation",
                                  [](sqlite_statement const& row)
                                  {
                                      return bot_capability{row.column_int64(0), std::string(row.column_text(1)), row.column_int64(2) != 0,
                                                            std::string(row.column_text(3)), row.column_int64(4) != 0,
                                                            row.column_int64(5) != 0, row.column_int64(6) != 0};
                                  }, identity.bot.id);
        if (!targets)
            return std::unexpected(targets.error());
        auto heartbeat = query_row(db, "SELECT seen,unixepoch()-seen BETWEEN 0 AND 90 FROM agent_snapshots WHERE key_id=?",
                                   [](sqlite_statement const& row) { return std::pair{row.column_int64(0), row.column_int64(1) != 0}; },
                                   identity.key_id);
        if (!heartbeat)
            return std::unexpected(heartbeat.error());
        auto const [seen, online] = heartbeat->value_or(std::pair{0, false});
        return bot_profile{true, std::move(identity.bot), std::move(*targets), seen, online};
    }
    if (!identity.bot.can_receive)
        return 403;
    bot_updates updates;
    std::optional<bot_file> file;
    auto rows = for_each_row(db, kBotInbox, [&](sqlite_statement const& row)
    {
        if (query.file)
        {
            if (!row.column_text(1).empty())
                file = bot_file{std::string(row.column_text(1)), row.column_int64(2), std::string(row.column_text(3))};
            return;
        }
        if (!updates.items.empty())
            updates.items.push_back(',');
        updates.items.append(row.column_text(0));
    }, identity.bot.id, *query.offset, int(query.extended), int(query.file));
    if (!rows)
        return std::unexpected(rows.error());
    if (!query.file)
        return updates;
    if (!file)
        return 403;
    return std::move(*file);
}
