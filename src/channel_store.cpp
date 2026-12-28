#include "channel_store.hpp"

#include <utility>

#include "conversation_store.hpp"
#include "server_sql.hpp"
#include "timestamp.hpp"

std::expected<channel_page, sqlite_error> list_channels(sqlite_database& db, std::int64_t user, std::string_view query, std::int64_t before)
{
    auto rows = query_rows(
        db,
        kListChannels,
        [](sqlite_statement const& row)
        {
            return channel_entry{row.column_int64(0),
                                 std::string(row.column_text(1)),
                                 row.column_int64(2),
                                 row.column_int64(3),
                                 row.column_int64(4) != 0,
                                 std::string(row.column_text(5))};
        },
        user,
        query,
        before);
    if (!rows)
    {
        return std::unexpected(std::move(rows.error()));
    }
    channel_page page{std::move(*rows)};
    if (page.channels.size() > 20)
    {
        page.channels.pop_back();
        page.next = page.channels.back().conversation;
    }
    return page;
}

std::expected<std::int64_t, sqlite_error> create_channel(sqlite_database& db, std::int64_t user, std::string_view title)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
    }
    if (auto error = db.exec("INSERT INTO conversations(kind,title,owner_id,activity) VALUES('channel',?,?,?)", title, user, epoch_milliseconds());
        error)
    {
        return std::unexpected(std::move(error));
    }
    auto const channel = db.last_insert_rowid();
    if (auto error = db.exec("INSERT INTO conversation_members(conversation_id,user_id) VALUES(?,?)", channel, user); error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return channel;
}

std::expected<std::variant<channel_change, channel_rejection>, sqlite_error> change_channel(sqlite_database& db,
                                                                                            std::int64_t user,
                                                                                            std::int64_t channel,
                                                                                            channel_action action)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
    }
    auto owner = query_row(
        db,
        "SELECT owner_id FROM conversations WHERE kind='channel' AND id=? AND owner_id IS NOT NULL",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        channel);
    if (!owner)
    {
        return std::unexpected(std::move(owner.error()));
    }
    if (!*owner)
    {
        if (action == channel_action::kDelete)
        {
            auto prior = row_exists(db, "SELECT 1 FROM dissolved_groups WHERE conversation_id=? AND owner_id=?", channel, user);
            if (!prior)
            {
                return std::unexpected(std::move(prior.error()));
            }
            if (*prior)
            {
                return channel_change{};
            }
        }
        return channel_rejection::kUnavailable;
    }
    channel_change change;
    switch (action)
    {
        case channel_action::kDelete:
        {
            if (**owner != user)
            {
                return channel_rejection::kPermissionDenied;
            }
            auto former = erase_group(db, channel, user);
            if (!former)
            {
                return std::unexpected(std::move(former.error()));
            }
            change.removed = std::move(*former);
            change.changed = true;
            break;
        }
        case channel_action::kUnsubscribe:
        {
            if (**owner == user)
            {
                return channel_rejection::kPermissionDenied;
            }
            if (auto error = remove_group_membership(db, channel, user); error)
            {
                return std::unexpected(std::move(error));
            }
            change.changed = db.changes() != 0;
            if (change.changed)
            {
                change.removed.push_back(user);
            }
            break;
        }
        case channel_action::kSubscribe:
        {
            auto added = exec_changed(db,
                                      R"SQL(
                INSERT INTO conversation_members(conversation_id,user_id,last_read_message_id)
                VALUES(?1,?2,coalesce((SELECT max(id) FROM messages WHERE conversation_id=?1),0))
                ON CONFLICT(conversation_id,user_id) DO NOTHING
            )SQL",
                                      channel,
                                      user);
            if (!added)
            {
                return std::unexpected(std::move(added.error()));
            }
            change.changed = *added;
            break;
        }
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return change;
}
