#include "account_store.hpp"

#include <algorithm>
#include <string>
#include <utility>

#include "conversation_store.hpp"
#include "user_store.hpp"

namespace
{
struct conversation_membership
{
    std::int64_t conversation;
    bool owner;
    std::optional<std::int64_t> successor;
};

sqlite_error leave_conversations(sqlite_database& db, std::int64_t user, account_deletion& deletion)
{
    auto memberships = query_rows(
        db,
        R"SQL(
        SELECT c.id,c.owner_id=?1,(SELECT s.user_id FROM conversation_members s WHERE c.kind='group' AND s.conversation_id=c.id AND s.user_id<>?1
                                   AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=s.user_id)
                                   ORDER BY s.is_admin DESC,s.rowid LIMIT 1)
        FROM conversation_members m JOIN conversations c ON c.id=m.conversation_id AND c.kind IN ('group','channel')
        WHERE m.user_id=?1 ORDER BY c.id
    )SQL",
        [](sqlite_statement const& row)
        {
            return conversation_membership{
                row.column_int64(0), row.column_int64(1) != 0, row.column_is_null(2) ? std::nullopt : std::optional(row.column_int64(2))};
        },
        user);
    if (!memberships)
    {
        return std::move(memberships.error());
    }
    for (auto const& [group, owner, successor] : *memberships)
    {
        if (owner && !successor)
        {
            auto erased = erase_group(db, group, user);
            if (!erased)
            {
                return std::move(erased.error());
            }
            deletion.removals.push_back({group, std::move(*erased)});
            continue;
        }
        if (owner)
        {
            if (auto error = transfer_group_ownership(db, group, user, *successor); error)
            {
                return error;
            }
        }
        if (auto error = remove_group_membership(db, group, user); error)
        {
            return error;
        }
        deletion.changed_groups.push_back(group);
    }
    return {};
}

std::expected<std::vector<std::int64_t>, sqlite_error> read_ids(sqlite_database& db, std::string_view sql, std::int64_t user)
{
    return query_rows(db, sql, [](sqlite_statement const& row) { return row.column_int64(0); }, user);
}

void merge(std::vector<std::int64_t>& target, std::vector<std::int64_t> const& source)
{
    target.insert(target.end(), source.begin(), source.end());
    std::ranges::sort(target);
    auto const duplicates = std::ranges::unique(target);
    target.erase(duplicates.begin(), duplicates.end());
}
}

std::expected<std::optional<account_deletion>, sqlite_error> delete_account(sqlite_database& db,
                                                                            std::int64_t user,
                                                                            std::string_view password_hash,
                                                                            std::int64_t now)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto avatar = query_row(
        db,
        "SELECT avatar_revision,EXISTS(SELECT 1 FROM user_avatars WHERE user_id=?1) FROM users WHERE id=?1 AND password_hash=?2 AND deleted_at IS "
        "NULL",
        [](sqlite_statement const& row) { return chat::avatar_state{row.column_int64(0), row.column_int64(1) != 0}; },
        user,
        password_hash);
    if (!avatar)
    {
        return std::unexpected(std::move(avatar.error()));
    }
    if (!*avatar)
    {
        return std::nullopt;
    }

    account_deletion deletion;
    if ((*avatar)->present)
    {
        deletion.cleared_avatar = chat::avatar_state{(*avatar)->revision + 1, false};
    }
    auto audience = read_avatar_recipients(db, user);
    if (!audience)
    {
        return std::unexpected(std::move(audience.error()));
    }
    deletion.profile_audience = std::move(*audience);
    auto peers = read_ids(db,
                          R"SQL(
        SELECT contact_id FROM contacts WHERE owner_id=?1
        UNION SELECT CASE WHEN requester_id=?1 THEN recipient_id ELSE requester_id END
              FROM friend_requests WHERE requester_id=?1 OR recipient_id=?1
    )SQL",
                          user);
    if (!peers)
    {
        return std::unexpected(std::move(peers.error()));
    }
    deletion.friendship_peers = std::move(*peers);
    merge(deletion.profile_audience, deletion.friendship_peers);

    auto revoked = read_ids(db, "DELETE FROM login_sessions WHERE user_id=?1 RETURNING id", user);
    if (!revoked)
    {
        return std::unexpected(std::move(revoked.error()));
    }
    deletion.revoked_logins = std::move(*revoked);

    if (auto error = leave_conversations(db, user, deletion); error)
    {
        return std::unexpected(std::move(error));
    }
    auto applications = read_ids(db, "DELETE FROM group_join_requests WHERE user_id=?1 RETURNING conversation_id", user);
    if (!applications)
    {
        return std::unexpected(std::move(applications.error()));
    }
    merge(deletion.changed_groups, *applications);

    for (auto const* sql : {"DELETE FROM contacts WHERE owner_id=?1 OR contact_id=?1",
                            "DELETE FROM friend_requests WHERE requester_id=?1 OR recipient_id=?1",
                            "DELETE FROM friend_groups WHERE owner_id=?1",
                            "DELETE FROM conversation_folders WHERE owner_id=?1",
                            "DELETE FROM conversation_drafts WHERE user_id=?1",
                            "DELETE FROM message_bookmarks WHERE user_id=?1",
                            "DELETE FROM group_member_mutes WHERE user_id=?1",
                            "DELETE FROM user_avatars WHERE user_id=?1",
                            "DELETE FROM user_blocks WHERE owner_id=?1 OR blocked_id=?1"})
    {
        if (auto error = db.exec(sql, user); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = db.exec("UPDATE attachment_uploads SET state='discarding',touched=?2 WHERE user_id=?1 AND state<>'discarding'", user, now);
        error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto error = db.exec(R"SQL(
        UPDATE users SET username='@deleted:'||id,nickname=?2,signature='',password_hash=?3,
                         avatar_revision=avatar_revision+?4,deleted_at=?5
        WHERE id=?1
    )SQL",
                             user,
                             kDeletedAccountNickname,
                             std::string(60, '*'),
                             deletion.cleared_avatar ? 1 : 0,
                             now);
        error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return deletion;
}
