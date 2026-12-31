#include "friendship_store.hpp"

#include <utility>

#include "timestamp.hpp"
#include "user_block_store.hpp"
#include "user_store.hpp"

namespace
{
using chat::friendship_state;

chat::user read_user(sqlite_statement const& row, int nickname_column)
{
    return {row.column_int64(0),
            std::string(row.column_text(1)),
            {row.column_int64(2), row.column_int64(3) != 0},
            std::string(row.column_text(nickname_column))};
}
}

std::expected<std::variant<friendship_change, friendship_rejection>, sqlite_error> change_friendship(sqlite_database& db,
                                                                                                     std::int64_t caller,
                                                                                                     std::int64_t peer,
                                                                                                     friendship_action action)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }

    auto snapshot = query_row(
        db,
        R"SQL(
            SELECT u.id, u.username, u.avatar_revision, EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),
                   EXISTS(SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=?2),
                   (SELECT requester_id FROM friend_requests WHERE (requester_id=?1 AND recipient_id=?2)
                                                            OR (requester_id=?2 AND recipient_id=?1)),
                   (SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(?1,?2)
                                                                    AND direct_user_high=max(?1,?2)),u.nickname
            FROM users u WHERE u.id=?2 AND EXISTS(SELECT 1 FROM users WHERE id=?1)
              AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?2)
        )SQL",
        [caller](sqlite_statement const& row)
        {
            friendship_change change;
            change.result.user = read_user(row, 7);
            change.direct_conversation = row.column_int64(6);
            auto const requester = row.column_int64(5);
            change.previous = friendship_state::kNone;
            if (row.column_int64(4) != 0)
            {
                change.previous = friendship_state::kAccepted;
            }
            else if (requester != 0)
            {
                change.previous = requester == caller ? friendship_state::kOutgoingPending : friendship_state::kIncomingPending;
            }
            return change;
        },
        caller,
        peer);
    if (!snapshot)
    {
        return std::unexpected(std::move(snapshot.error()));
    }
    if (!*snapshot)
    {
        return friendship_rejection::kUserNotFound;
    }
    if (action != friendship_action::kRemove)
    {
        auto deleted = account_deleted(db, peer);
        if (!deleted)
        {
            return std::unexpected(std::move(deleted.error()));
        }
        if (*deleted)
        {
            return friendship_rejection::kAccountDeleted;
        }
    }
    auto change = std::move(**snapshot);
    change.result.state = change.previous;

    switch (action)
    {
        case friendship_action::kRequest:
            if (change.previous == friendship_state::kAccepted)
            {
                return friendship_rejection::kAlreadyFriends;
            }
            if (auto relation = read_block_relation(db, caller, peer); !relation)
            {
                return std::unexpected(std::move(relation.error()));
            }
            else if (*relation != block_relation::kNone)
            {
                return *relation == block_relation::kPeerBlocked ? friendship_rejection::kPeerBlocked : friendship_rejection::kBlockedByPeer;
            }
            if (change.previous == friendship_state::kNone)
            {
                if (auto error = db.exec(
                        "INSERT INTO friend_requests(requester_id,recipient_id,created_at) VALUES(?1,?2,?3)", caller, peer, epoch_milliseconds());
                    error)
                {
                    return std::unexpected(std::move(error));
                }
                change.result.state = friendship_state::kOutgoingPending;
            }
            break;
        case friendship_action::kAccept:
        case friendship_action::kReject:
            if (change.previous != friendship_state::kIncomingPending)
            {
                return friendship_rejection::kNoIncomingRequest;
            }
            if (auto error = db.exec("DELETE FROM friend_requests WHERE requester_id=?2 AND recipient_id=?1", caller, peer); error)
            {
                return std::unexpected(std::move(error));
            }
            change.result.state = friendship_state::kNone;
            if (action == friendship_action::kAccept)
            {
                if (auto error = db.exec(
                        "INSERT INTO contacts(owner_id,contact_id,created_at) VALUES(?1,?2,?3),(?2,?1,?3)", caller, peer, epoch_milliseconds());
                    error)
                {
                    return std::unexpected(std::move(error));
                }
                change.result.state = friendship_state::kAccepted;
            }
            break;
        case friendship_action::kRemove:
            if (change.previous != friendship_state::kAccepted)
            {
                break;
            }
            if (auto error = db.exec("DELETE FROM contacts WHERE (owner_id=?1 AND contact_id=?2)"
                                     " OR (owner_id=?2 AND contact_id=?1)",
                                     caller,
                                     peer);
                error)
            {
                return std::unexpected(std::move(error));
            }
            change.result.state = friendship_state::kNone;
            break;
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return change;
}

std::expected<chat::friend_requests_result, sqlite_error> read_friend_requests(sqlite_database& db, std::int64_t user)
{
    chat::friend_requests_result result;
    return for_each_row(
               db,
               R"SQL(
        SELECT u.id, u.username, u.avatar_revision, EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),
               f.created_at, f.requester_id=?1,u.nickname
        FROM friend_requests f JOIN users u ON u.id=CASE WHEN f.requester_id=?1 THEN f.recipient_id ELSE f.requester_id END
        WHERE f.requester_id=?1 OR f.recipient_id=?1 ORDER BY f.created_at DESC, u.id DESC
    )SQL",
               [&result](sqlite_statement const& row)
               {
                   auto& requests = row.column_int64(5) ? result.outgoing : result.incoming;
                   requests.push_back({read_user(row, 6), row.column_int64(4)});
               },
               user)
        .transform([&result] { return std::move(result); });
}

std::expected<std::string, sqlite_error> read_contacts(sqlite_database& db, std::int64_t user)
{
    return query_row(
               db,
               R"SQL(
        SELECT json_object('groups',json((SELECT json_group_array(name) FROM
                    (SELECT name FROM friend_groups WHERE owner_id=?1 ORDER BY name COLLATE chat_natural))),
                'users',json((SELECT json_group_array(json_object('id',id,'username',username,'nickname',nickname,'avatar_revision',rev,
                    'has_avatar',json(CASE WHEN avatar THEN 'true' ELSE 'false' END),'remark',remark,'group',grp))
                    FROM (SELECT u.id,u.username,u.nickname,u.avatar_revision rev,a.user_id IS NOT NULL avatar,c.remark,coalesce(c.friend_group,'') grp
                        FROM contacts c JOIN users u ON u.id=c.contact_id LEFT JOIN user_avatars a ON a.user_id=u.id
                        WHERE c.owner_id=?1 ORDER BY u.username COLLATE chat_natural,u.id))))
    )SQL",
               [](sqlite_statement const& row) { return std::string(row.column_text(0)); },
               user)
        .transform([](auto json) { return std::move(json).value_or(std::string{}); });
}

std::expected<bool, sqlite_error> set_friend_remark(sqlite_database& db, std::int64_t owner, std::int64_t contact, std::string_view remark)
{
    return exec_changed_unless_conflict(db, "UPDATE contacts SET remark=?3 WHERE owner_id=?1 AND contact_id=?2", owner, contact, remark);
}

std::expected<bool, sqlite_error> move_friend(sqlite_database& db, std::int64_t owner, std::int64_t contact, std::string_view group)
{
    return exec_changed_unless_conflict(
        db, "UPDATE contacts SET friend_group=nullif(?3,'') WHERE owner_id=?1 AND contact_id=?2", owner, contact, group);
}

std::expected<bool, sqlite_error> create_friend_group(sqlite_database& db, std::int64_t owner, std::string_view name)
{
    return exec_changed_unless_conflict(db, "INSERT INTO friend_groups(owner_id,name) VALUES(?1,?2)", owner, name);
}

std::expected<bool, sqlite_error> rename_friend_group(sqlite_database& db, std::int64_t owner, std::string_view group, std::string_view name)
{
    return exec_changed_unless_conflict(db, "UPDATE friend_groups SET name=?3 WHERE owner_id=?1 AND name=?2", owner, group, name);
}

std::expected<bool, sqlite_error> delete_friend_group(sqlite_database& db, std::int64_t owner, std::string_view group)
{
    return exec_changed_unless_conflict(db, "DELETE FROM friend_groups WHERE owner_id=?1 AND name=?2", owner, group);
}
