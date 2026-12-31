#include "user_block_store.hpp"

#include <string>
#include <utility>

#include "user_store.hpp"

namespace
{

chat::user read_user(sqlite_statement const& row)
{
    return {row.column_int64(0), std::string(row.column_text(1)), {row.column_int64(2), row.column_int64(3) != 0}, std::string(row.column_text(4))};
}

constexpr auto kSelectUser = "SELECT u.id,u.username,u.avatar_revision,EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),u.nickname FROM users u";

}

std::expected<block_relation, sqlite_error> read_block_relation(sqlite_database& db, std::int64_t actor, std::int64_t peer)
{
    auto row = query_row(
        db,
        R"SQL(
        SELECT EXISTS(SELECT 1 FROM user_blocks WHERE owner_id=?1 AND blocked_id=?2),
               EXISTS(SELECT 1 FROM user_blocks WHERE owner_id=?2 AND blocked_id=?1)
    )SQL",
        [](sqlite_statement const& row)
        {
            return row.column_int64(0) != 0   ? block_relation::kPeerBlocked
                   : row.column_int64(1) != 0 ? block_relation::kBlockedByPeer
                                              : block_relation::kNone;
        },
        actor,
        peer);
    return row.transform([](auto const& value) { return value.value_or(block_relation::kNone); });
}

std::expected<block_relation, sqlite_error> read_block_relation(sqlite_database& db, std::int64_t actor, std::span<std::int64_t const> people)
{
    auto result = block_relation::kNone;
    for (auto const person : people)
    {
        auto relation = read_block_relation(db, actor, person);
        if (!relation)
        {
            return relation;
        }
        if (*relation == block_relation::kPeerBlocked)
        {
            return relation;
        }
        if (*relation == block_relation::kBlockedByPeer)
        {
            result = *relation;
        }
    }
    return result;
}

std::expected<std::variant<block_change, block_rejection>, sqlite_error> set_user_block(
    sqlite_database& db, std::int64_t owner, std::int64_t target, bool blocked, std::int64_t now)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
    }
    auto user = query_row(db,
                          std::string(kSelectUser) + " WHERE u.id=?1 AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?1 AND owner_id<>?2)",
                          read_user, target, owner);
    if (!user)
    {
        return std::unexpected(std::move(user.error()));
    }
    if (!*user)
    {
        return block_rejection::kUserNotFound;
    }
    if (blocked)
    {
        auto deleted = account_deleted(db, target);
        if (!deleted)
        {
            return std::unexpected(std::move(deleted.error()));
        }
        if (*deleted)
        {
            return block_rejection::kAccountDeleted;
        }
    }
    block_change change{std::move(**user)};
    auto changed =
        blocked
            ? exec_changed(db, "INSERT INTO user_blocks(owner_id,blocked_id,created_at) VALUES(?1,?2,?3) ON CONFLICT DO NOTHING", owner, target, now)
            : exec_changed(db, "DELETE FROM user_blocks WHERE owner_id=?1 AND blocked_id=?2", owner, target);
    if (!changed)
    {
        return std::unexpected(std::move(changed.error()));
    }
    change.changed = *changed;
    if (blocked)
    {
        auto removed = exec_changed(
            db, "DELETE FROM friend_requests WHERE (requester_id=?1 AND recipient_id=?2) OR (requester_id=?2 AND recipient_id=?1)", owner, target);
        if (!removed)
        {
            return std::unexpected(std::move(removed.error()));
        }
        change.requests_removed = *removed;
    }
    if (auto error = tx->commit())
    {
        return std::unexpected(std::move(error));
    }
    return change;
}

std::expected<std::vector<chat::user>, sqlite_error> read_blocked_users(sqlite_database& db, std::int64_t owner)
{
    return query_rows(db,
                      std::string(kSelectUser) + " JOIN user_blocks b ON b.blocked_id=u.id WHERE b.owner_id=?1 ORDER BY b.created_at DESC,u.id DESC",
                      read_user,
                      owner);
}
