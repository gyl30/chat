#include "friendship_store.hpp"

#include <utility>

#include "timestamp.hpp"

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

    friendship_change change;
    {
        auto snapshot = db.prepare(R"SQL(
            SELECT u.id, u.username, u.avatar_revision, EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),
                   EXISTS(SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=?2),
                   (SELECT requester_id FROM friend_requests WHERE (requester_id=?1 AND recipient_id=?2)
                                                            OR (requester_id=?2 AND recipient_id=?1)),
                   (SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(?1,?2)
                                                                    AND direct_user_high=max(?1,?2)),u.nickname
            FROM users u WHERE u.id=?2 AND EXISTS(SELECT 1 FROM users WHERE id=?1)
        )SQL",
                                   caller,
                                   peer);
        if (!snapshot)
        {
            return std::unexpected(std::move(snapshot.error()));
        }
        auto row = snapshot->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            return friendship_rejection::kUserNotFound;
        }
        change.result.user = read_user(*snapshot, 7);
        change.direct_conversation = snapshot->column_int64(6);
        auto const requester = snapshot->column_int64(5);
        change.previous = friendship_state::kNone;
        if (snapshot->column_int64(4) != 0)
        {
            change.previous = friendship_state::kAccepted;
        }
        else if (requester != 0)
        {
            change.previous = requester == caller ? friendship_state::kOutgoingPending : friendship_state::kIncomingPending;
        }
    }
    change.result.state = change.previous;

    switch (action)
    {
        case friendship_action::kRequest:
            if (change.previous == friendship_state::kAccepted)
            {
                return friendship_rejection::kAlreadyFriends;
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
        case friendship_action::kCancel:
            if (change.previous == friendship_state::kOutgoingPending)
            {
                if (auto error = db.exec("DELETE FROM friend_requests WHERE requester_id=?1 AND recipient_id=?2", caller, peer); error)
                {
                    return std::unexpected(std::move(error));
                }
                change.result.state = friendship_state::kNone;
            }
            break;
        case friendship_action::kRemove:
            if (auto error = db.exec("DELETE FROM friend_requests WHERE (requester_id=?1 AND recipient_id=?2)"
                                     " OR (requester_id=?2 AND recipient_id=?1)",
                                     caller,
                                     peer);
                error)
            {
                return std::unexpected(std::move(error));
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
    auto statement = db.prepare(R"SQL(
        SELECT u.id, u.username, u.avatar_revision, EXISTS(SELECT 1 FROM user_avatars WHERE user_id=u.id),
               f.created_at, f.requester_id=?1,u.nickname
        FROM friend_requests f JOIN users u ON u.id=CASE WHEN f.requester_id=?1 THEN f.recipient_id ELSE f.requester_id END
        WHERE f.requester_id=?1 OR f.recipient_id=?1 ORDER BY f.created_at DESC, u.id DESC
    )SQL",
                                user);
    if (!statement)
    {
        return std::unexpected(std::move(statement.error()));
    }
    chat::friend_requests_result result;
    for (;;)
    {
        auto row = statement->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            return result;
        }
        auto& requests = statement->column_int64(5) ? result.outgoing : result.incoming;
        requests.push_back({read_user(*statement, 6), statement->column_int64(4)});
    }
}

std::expected<std::string, sqlite_error> read_contacts(sqlite_database& db, std::int64_t user)
{
    auto q = db.prepare(R"SQL(
        SELECT json_object('groups',json((SELECT json_group_array(name) FROM
                    (SELECT name FROM friend_groups WHERE owner_id=?1 ORDER BY name))),
                'users',json((SELECT json_group_array(json_object('id',id,'username',username,'nickname',nickname,'avatar_revision',rev,
                    'has_avatar',json(CASE WHEN avatar THEN 'true' ELSE 'false' END),'remark',remark,'group',grp))
                    FROM (SELECT u.id,u.username,u.nickname,u.avatar_revision rev,a.user_id IS NOT NULL avatar,c.remark,coalesce(c.friend_group,'') grp
                        FROM contacts c JOIN users u ON u.id=c.contact_id LEFT JOIN user_avatars a ON a.user_id=u.id
                        WHERE c.owner_id=?1 ORDER BY u.username,u.id))))
    )SQL",
                        user);
    if (!q)
    {
        return std::unexpected(q.error());
    }
    if (auto row = q->step(); !row)
    {
        return std::unexpected(row.error());
    }
    return std::string(q->column_text(0));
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
