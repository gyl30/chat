#include "conversation_store.hpp"

#include <utility>

#include "server_sql.hpp"
#include "timestamp.hpp"
#include "user_block_store.hpp"
#include "user_store.hpp"

namespace
{
std::expected<bool, sqlite_error> all_contacts(sqlite_database& db, std::int64_t actor, std::span<std::int64_t const> people, bool group)
{
    auto statement = db.prepare(group ? "SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=?2 "
                                        "AND NOT EXISTS(SELECT 1 FROM bots WHERE user_id=?2)"
                                      : "SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=?2");
    if (!statement)
    {
        return std::unexpected(std::move(statement.error()));
    }
    if (auto error = statement->bind(1, actor); error)
    {
        return std::unexpected(std::move(error));
    }
    for (auto person : people)
    {
        if (auto error = statement->bind(2, person); error)
        {
            return std::unexpected(std::move(error));
        }
        auto row = statement->step();
        if (!row || !*row)
        {
            return row;
        }
        if (auto error = statement->reset(); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    return true;
}

std::optional<group_member_rejection> blocked_member(block_relation relation)
{
    switch (relation)
    {
        case block_relation::kPeerBlocked:
            return group_member_rejection::kPeerBlocked;
        case block_relation::kBlockedByPeer:
            return group_member_rejection::kBlockedByPeer;
        case block_relation::kNone:
            break;
    }
    return std::nullopt;
}

constexpr std::string_view kInsertMember = R"SQL(
    INSERT INTO conversation_members(conversation_id,user_id,joined_message_id) VALUES(?1,?2,?3)
    ON CONFLICT(conversation_id,user_id) DO NOTHING
)SQL";
}

std::expected<std::variant<std::int64_t, direct_rejection>, sqlite_error> open_direct(sqlite_database& db, std::int64_t user, std::int64_t peer)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto deleted = account_deleted(db, peer);
    if (!deleted)
    {
        return std::unexpected(std::move(deleted.error()));
    }
    if (*deleted)
    {
        return direct_rejection::kAccountDeleted;
    }
    auto allowed = all_contacts(db, user, std::span(&peer, 1), false);
    if (!allowed)
    {
        return std::unexpected(std::move(allowed.error()));
    }
    if (!*allowed)
    {
        return direct_rejection::kContactRequired;
    }
    if (auto error = db.exec(
            R"SQL(
        INSERT INTO conversations(kind,direct_user_low,direct_user_high,activity)
        VALUES('direct',min(?1,?2),max(?1,?2),?3)
        ON CONFLICT(direct_user_low,direct_user_high) WHERE kind='direct' DO NOTHING
    )SQL",
            user,
            peer,
            epoch_milliseconds());
        error)
    {
        return std::unexpected(std::move(error));
    }
    auto found = query_row(
        db,
        "SELECT id FROM conversations WHERE kind='direct' AND direct_user_low=min(?1,?2) AND direct_user_high=max(?1,?2)",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        user,
        peer);
    if (!found)
    {
        return std::unexpected(std::move(found.error()));
    }
    if (!*found)
    {
        return direct_rejection::kContactRequired;
    }
    auto const id = **found;
    for (auto member : {user, peer})
    {
        if (auto error = db.exec(kInsertMember, id, member, 0); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return id;
}

std::expected<std::variant<std::int64_t, group_member_rejection>, sqlite_error> create_group(sqlite_database& db,
                                                                                             std::int64_t owner,
                                                                                             std::string_view title,
                                                                                             std::span<std::int64_t const> members)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto allowed = all_contacts(db, owner, members, true);
    if (!allowed)
    {
        return std::unexpected(std::move(allowed.error()));
    }
    if (!*allowed)
    {
        return group_member_rejection::kContactRequired;
    }
    auto relation = read_block_relation(db, owner, members);
    if (!relation)
    {
        return std::unexpected(std::move(relation.error()));
    }
    if (auto rejected = blocked_member(*relation))
    {
        return *rejected;
    }
    if (auto error = db.exec("INSERT INTO conversations(kind,title,owner_id,activity) VALUES('group',?1,?2,?3)", title, owner, epoch_milliseconds());
        error)
    {
        return std::unexpected(std::move(error));
    }
    auto const id = db.last_insert_rowid();
    if (auto error = db.exec(kInsertMember, id, owner, 0); error)
    {
        return std::unexpected(std::move(error));
    }
    for (auto member : members)
    {
        if (auto error = db.exec(kInsertMember, id, member, 0); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return id;
}

std::expected<std::string, sqlite_error> read_changed_conversations(sqlite_database& db, std::int64_t user, std::int64_t since)
{
    return query_row(db, kSyncConversations, [](sqlite_statement const& row) { return std::string(row.column_text(0)); }, user, since)
        .transform([](auto json) { return std::move(json).value_or(std::string{}); });
}

std::expected<std::vector<chat::conversation_member>, sqlite_error> read_conversation_members(sqlite_database& db,
                                                                                              std::int64_t conversation,
                                                                                              std::int64_t actor)
{
    return query_rows(
        db,
        R"SQL(
        SELECT u.id,coalesce('bot@'||binding.alias,u.username),u.id=c.owner_id,m.is_admin,u.avatar_revision,a.user_id IS NOT NULL,
               coalesce(p.until,0),u.nickname,coalesce(ct.remark,''),m.joined_message_id
        FROM conversation_members own
        JOIN conversations c ON c.id=own.conversation_id
        JOIN conversation_members m ON m.conversation_id=c.id
        JOIN users u ON u.id=m.user_id
        LEFT JOIN bot_bindings binding ON binding.conversation_id=c.id AND binding.bot_id=m.user_id
         LEFT JOIN contacts ct ON ct.owner_id=?2 AND ct.contact_id=u.id
        LEFT JOIN user_avatars a ON a.user_id=u.id
        LEFT JOIN group_member_mutes p ON p.conversation_id=c.id AND p.user_id=u.id
        WHERE own.conversation_id=?1 AND own.user_id=?2 AND (c.kind<>'channel' OR m.user_id=c.owner_id) ORDER BY u.id
    )SQL",
        [](sqlite_statement const& row)
        {
            auto const role = row.column_int64(2)   ? chat::member_role::kOwner
                              : row.column_int64(3) ? chat::member_role::kAdmin
                                                    : chat::member_role::kMember;
            return chat::conversation_member{row.column_int64(0),
                                             std::string(row.column_text(1)),
                                             role,
                                             {row.column_int64(4), row.column_int64(5) != 0},
                                             row.column_int64(6),
                                             std::string(row.column_text(7)),
                                             std::string(row.column_text(8)),
                                             row.column_int64(9)};
        },
        conversation,
        actor);
}

std::expected<send_access, sqlite_error> can_send_to_conversation(sqlite_database& db, std::int64_t conversation, std::int64_t actor)
{
    struct speaker
    {
        bool muted;
        std::int64_t peer;
        bool deleted;
    };
    auto found = query_row(
        db,
        R"SQL(
        SELECT coalesce(c.kind='group' AND own.is_admin=0 AND own.user_id<>c.owner_id
                        AND (g.conversation_id IS NOT NULL OR p.until=-1 OR p.until>?3),0),
               coalesce(peer.id,0),peer.deleted_at IS NOT NULL
        FROM conversations c JOIN conversation_members own ON c.id=own.conversation_id AND own.user_id=?1
        LEFT JOIN users peer ON c.kind='direct'
            AND peer.id=CASE WHEN c.direct_user_low=?1 THEN c.direct_user_high ELSE c.direct_user_low END
        LEFT JOIN group_mutes g ON g.conversation_id=c.id
        LEFT JOIN group_member_mutes p ON p.conversation_id=c.id AND p.user_id=?1
        WHERE c.id=?2 AND (c.kind='group' OR (c.kind='channel' AND c.owner_id=?1) OR peer.deleted_at IS NOT NULL OR EXISTS(
            SELECT 1 FROM contacts WHERE owner_id=?1 AND contact_id=peer.id))
    )SQL",
        [](sqlite_statement const& row) { return speaker{row.column_int64(0) != 0, row.column_int64(1), row.column_int64(2) != 0}; },
        actor,
        conversation,
        epoch_milliseconds());
    if (!found)
    {
        return std::unexpected(std::move(found.error()));
    }
    if (!*found)
    {
        return send_access::kUnavailable;
    }
    if ((*found)->deleted)
    {
        return send_access::kAccountDeleted;
    }
    if ((*found)->muted)
    {
        return send_access::kMuted;
    }
    if ((*found)->peer == 0)
    {
        return send_access::kAllowed;
    }
    return read_block_relation(db, actor, (*found)->peer)
        .transform(
            [](block_relation relation)
            {
                return relation == block_relation::kPeerBlocked     ? send_access::kPeerBlocked
                       : relation == block_relation::kBlockedByPeer ? send_access::kBlockedByPeer
                                                                    : send_access::kAllowed;
            });
}

std::expected<std::optional<chat::member_role>, sqlite_error> read_group_role(sqlite_database& db, std::int64_t group, std::int64_t actor)
{
    return query_row(
        db,
        R"SQL(
        SELECT c.owner_id=m.user_id,m.is_admin
        FROM conversations c JOIN conversation_members m ON m.conversation_id=c.id
        WHERE c.kind='group' AND c.id=?1 AND m.user_id=?2
    )SQL",
        [](sqlite_statement const& row)
        { return row.column_int64(0)   ? chat::member_role::kOwner
                 : row.column_int64(1) ? chat::member_role::kAdmin
                                       : chat::member_role::kMember; },
        group,
        actor);
}

std::expected<std::optional<group_member_rejection>, sqlite_error> check_group_manager(sqlite_database& db, std::int64_t group, std::int64_t actor)
{
    auto role = read_group_role(db, group, actor);
    if (!role)
    {
        return std::unexpected(std::move(role.error()));
    }
    if (!*role)
    {
        return group_member_rejection::kUnavailable;
    }
    if (**role == chat::member_role::kMember)
    {
        return group_member_rejection::kPermissionDenied;
    }
    return std::nullopt;
}

sqlite_error audit_group(sqlite_database& db, std::int64_t group, std::int64_t actor, std::string_view action, std::int64_t target)
{
    return db.exec("INSERT INTO group_audit(conversation_id,actor,action,target,created_at) VALUES(?,?,?,nullif(?,0),?)", group, actor, action,
                   target, epoch_milliseconds());
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_text(
    sqlite_database& db, std::int64_t group, std::int64_t actor, group_text_field field, std::string_view text)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto denied = check_group_manager(db, group, actor);
    if (!denied)
    {
        return std::unexpected(std::move(denied.error()));
    }
    if (*denied)
    {
        return **denied;
    }
    auto const query = field == group_text_field::kTitle         ? "UPDATE conversations SET title=?2 WHERE id=?1 AND title<>?2"
                       : field == group_text_field::kDescription ? "UPDATE conversations SET description=?2 WHERE id=?1 AND description<>?2"
                                                                 : "UPDATE conversations SET announcement=?2 WHERE id=?1 AND announcement<>?2";
    if (auto error = db.exec(query, group, text); error)
    {
        return std::unexpected(std::move(error));
    }
    bool const changed = db.changes() != 0;
    if (changed)
    {
        if (auto logged = audit_group(db, group, actor,
                                      field == group_text_field::kTitle         ? "rename"
                                      : field == group_text_field::kDescription ? "description"
                                                                                : "announcement",
                                      0);
            logged)
        {
            return std::unexpected(std::move(logged));
        }
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return changed;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_pin(sqlite_database& db,
                                                                                      std::int64_t group,
                                                                                      std::int64_t actor,
                                                                                      std::optional<std::int64_t> message)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    auto denied = check_group_manager(db, group, actor);
    if (!denied)
    {
        return std::unexpected(std::move(denied.error()));
    }
    if (*denied)
    {
        return **denied;
    }
    if (message)
    {
        auto target = row_exists(db,
                                 R"SQL(
            SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id
            WHERE m.conversation_id=?1 AND m.id=?2 AND m.deleted=0 AND own.user_id=?3 AND m.id>own.visible_after
        )SQL",
                                 group,
                                 *message,
                                 actor);
        if (!target)
        {
            return std::unexpected(std::move(target.error()));
        }
        if (!*target)
        {
            return group_member_rejection::kInvalidTarget;
        }
    }
    if (auto error = db.exec("UPDATE conversations SET pinned_message_id=?2 WHERE id=?1 AND pinned_message_id IS NOT ?2", group, message); error)
    {
        return std::unexpected(std::move(error));
    }
    bool const changed = db.changes() != 0;
    if (changed)
    {
        if (auto logged = audit_group(db, group, actor, message ? "pin" : "unpin", 0); logged)
        {
            return std::unexpected(std::move(logged));
        }
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return changed;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> invite_group_members(sqlite_database& db,
                                                                                             std::int64_t group,
                                                                                             std::int64_t actor,
                                                                                             std::span<std::int64_t const> invitees)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }

    struct group_state
    {
        bool manager;
        std::int64_t watermark;
    };
    auto state = query_row(
        db,
        R"SQL(
            SELECT c.owner_id=?2 OR own.is_admin,
                   coalesce((SELECT max(id) FROM messages WHERE conversation_id=?1),0)
            FROM conversations c
            JOIN conversation_members own ON own.conversation_id=c.id AND own.user_id=?2
            WHERE c.id=?1 AND c.kind='group'
        )SQL",
        [](sqlite_statement const& row) { return group_state{row.column_int64(0) != 0, row.column_int64(1)}; },
        group,
        actor);
    if (!state)
    {
        return std::unexpected(std::move(state.error()));
    }
    if (!*state)
    {
        return group_member_rejection::kUnavailable;
    }
    if (!(*state)->manager)
    {
        return group_member_rejection::kPermissionDenied;
    }
    auto const watermark = (*state)->watermark;
    for (auto invitee : invitees)
    {
        auto banned = query_row(
            db, "SELECT 1 FROM group_bans WHERE conversation_id=? AND user_id=?", [](sqlite_statement const& row) { return row.column_int64(0); },
            group, invitee);
        if (!banned)
        {
            return std::unexpected(std::move(banned.error()));
        }
        if (*banned)
        {
            return group_member_rejection::kPermissionDenied;
        }
        auto deleted = account_deleted(db, invitee);
        if (!deleted)
        {
            return std::unexpected(std::move(deleted.error()));
        }
        if (*deleted)
        {
            return group_member_rejection::kAccountDeleted;
        }
    }
    auto allowed = all_contacts(db, actor, invitees, true);
    if (!allowed)
    {
        return std::unexpected(std::move(allowed.error()));
    }
    if (!*allowed)
    {
        return group_member_rejection::kContactRequired;
    }
    auto relation = read_block_relation(db, actor, invitees);
    if (!relation)
    {
        return std::unexpected(std::move(relation.error()));
    }
    if (auto rejected = blocked_member(*relation))
    {
        return *rejected;
    }

    bool added = false;
    for (auto invitee : invitees)
    {
        if (auto error = db.exec(kInsertMember, group, invitee, watermark); error)
        {
            return std::unexpected(std::move(error));
        }
        added = added || db.changes() != 0;
        if (auto error = db.exec("DELETE FROM group_join_requests WHERE conversation_id=?1 AND user_id=?2", group, invitee); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (added)
    {
        if (auto logged = audit_group(db, group, actor, "invite", 0); logged)
        {
            return std::unexpected(std::move(logged));
        }
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return added;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> change_group_member(
    sqlite_database& db, std::int64_t group, std::int64_t actor, group_member_action action, std::int64_t target)
{
    using enum group_member_action;
    using enum group_member_rejection;

    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }

    struct member_roles
    {
        std::int64_t owner;
        bool actor_admin, target_member, target_admin;
    };
    auto roles = query_row(
        db,
        R"SQL(
            SELECT c.owner_id,own.is_admin,other.is_admin
            FROM conversations c
            JOIN conversation_members own ON own.conversation_id=c.id AND own.user_id=?2
            LEFT JOIN conversation_members other ON other.conversation_id=c.id AND other.user_id=?3
            WHERE c.id=?1 AND c.kind='group'
        )SQL",
        [](sqlite_statement const& row)
        { return member_roles{row.column_int64(0), row.column_int64(1) != 0, !row.column_is_null(2), row.column_int64(2) != 0}; },
        group,
        actor,
        target);
    if (!roles)
    {
        return std::unexpected(std::move(roles.error()));
    }
    if (!*roles)
    {
        return kUnavailable;
    }
    auto const [owner, actor_admin, target_member, target_admin] = **roles;

    bool const owner_action = action == kPromote || action == kDemote || action == kTransfer;
    if ((owner_action && actor != owner) || (action == kRemove && actor != owner && !actor_admin) || (action == kLeave && actor == owner))
    {
        return kPermissionDenied;
    }
    if (action != kLeave)
    {
        if (target == actor)
        {
            return kInvalidTarget;
        }
        if (!target_member)
        {
            return kMemberNotFound;
        }
    }

    switch (action)
    {
        case kPromote:
        case kDemote:
        {
            bool const enabled = action == kPromote;
            if (enabled == target_admin)
            {
                return false;
            }
            if (enabled)
            {
                auto bot = row_exists(db, "SELECT 1 FROM bots WHERE user_id=?", target);
                if (!bot)
                    return std::unexpected(bot.error());
                if (*bot)
                    return kPermissionDenied;
                auto current = query_row(
                    db,
                    "SELECT count(*) FROM conversation_members WHERE conversation_id=?1 AND is_admin=1",
                    [](sqlite_statement const& row) { return row.column_int64(0); },
                    group);
                if (!current)
                {
                    return std::unexpected(std::move(current.error()));
                }
                if (*current && **current >= 3)
                {
                    return kAdminLimit;
                }
            }
            if (auto error = db.exec(
                    "UPDATE conversation_members SET is_admin=?3 WHERE conversation_id=?1 AND user_id=?2", group, target, static_cast<int>(enabled));
                error)
            {
                return std::unexpected(std::move(error));
            }
            break;
        }
        case kTransfer:
            if (!target_admin)
            {
                return kPermissionDenied;
            }
            if (auto error = transfer_group_ownership(db, group, actor, target); error)
            {
                return std::unexpected(std::move(error));
            }
            break;
        case kRemove:
            if (target == owner || (actor != owner && target_admin))
            {
                return kPermissionDenied;
            }
            [[fallthrough]];
        case kLeave:
            if (auto error = remove_group_membership(db, group, action == kLeave ? actor : target); error)
            {
                return std::unexpected(std::move(error));
            }
            break;
    }

    if (auto logged = audit_group(db, group, actor,
                                  action == kPromote    ? "promote"
                                  : action == kDemote   ? "demote"
                                  : action == kTransfer ? "transfer"
                                  : action == kRemove   ? "remove"
                                                        : "leave",
                                  action == kLeave ? actor : target);
        logged)
    {
        return std::unexpected(std::move(logged));
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return true;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_speech(
    sqlite_database& db, std::int64_t group, std::int64_t actor, std::int64_t user, std::int64_t until, bool mute_all)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto denied = check_group_manager(db, group, actor);
    if (!denied)
    {
        return std::unexpected(std::move(denied.error()));
    }
    if (*denied)
    {
        return **denied;
    }
    sqlite_error error;
    if (user)
    {
        auto target = read_group_role(db, group, user);
        if (!target)
        {
            return std::unexpected(target.error());
        }
        if (!*target || **target != chat::member_role::kMember)
        {
            return *target ? group_member_rejection::kPermissionDenied : group_member_rejection::kMemberNotFound;
        }
        error = until ? db.exec(R"SQL(INSERT INTO group_member_mutes(conversation_id,user_id,until) VALUES(?1,?2,?3)
                             ON CONFLICT(conversation_id,user_id) DO UPDATE SET until=excluded.until WHERE until<>excluded.until)SQL",
                                group,
                                user,
                                until)
                      : db.exec("DELETE FROM group_member_mutes WHERE conversation_id=? AND user_id=?", group, user);
    }
    else
    {
        error = mute_all ? db.exec("INSERT INTO group_mutes(conversation_id) VALUES(?) ON CONFLICT DO NOTHING", group)
                         : db.exec("DELETE FROM group_mutes WHERE conversation_id=?", group);
    }
    if (error)
    {
        return std::unexpected(error);
    }
    bool const changed = db.changes() != 0;
    if (changed)
    {
        if (auto logged = audit_group(db, group, actor, user ? (until ? "mute" : "unmute") : (mute_all ? "mute_all" : "unmute_all"), user); logged)
        {
            return std::unexpected(std::move(logged));
        }
    }
    if (auto e = tx->commit(); e)
    {
        return std::unexpected(e);
    }
    return changed;
}

std::expected<std::variant<std::vector<std::int64_t>, group_member_rejection>, sqlite_error> dissolve_group(sqlite_database& db,
                                                                                                            std::int64_t group,
                                                                                                            std::int64_t actor)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto role = read_group_role(db, group, actor);
    if (!role)
    {
        return std::unexpected(role.error());
    }
    if (!*role)
    {
        auto prior = row_exists(db, "SELECT 1 FROM dissolved_groups WHERE conversation_id=? AND owner_id=?", group, actor);
        if (!prior)
        {
            return std::unexpected(prior.error());
        }
        if (*prior)
        {
            return std::vector<std::int64_t>{};
        }
        return group_member_rejection::kUnavailable;
    }
    if (**role != chat::member_role::kOwner)
    {
        return group_member_rejection::kPermissionDenied;
    }
    auto recipients = erase_group(db, group, actor);
    if (!recipients)
    {
        return std::unexpected(recipients.error());
    }
    if (auto e = tx->commit(); e)
    {
        return std::unexpected(e);
    }
    return std::move(*recipients);
}

sqlite_error transfer_group_ownership(sqlite_database& db, std::int64_t group, std::int64_t owner, std::int64_t successor)
{
    if (auto error =
            db.exec("UPDATE conversation_members SET is_admin=1 WHERE conversation_id=? AND user_id=?", group, owner);
        error)
    {
        return error;
    }
    if (auto error = db.exec("UPDATE conversations SET owner_id=?2 WHERE id=?1", group, successor); error)
        return error;
    return db.exec("UPDATE conversation_members SET is_admin=0 WHERE conversation_id=? AND user_id=?", group, successor);
}

sqlite_error remove_group_membership(sqlite_database& db, std::int64_t group, std::int64_t user)
{
    return db.exec("DELETE FROM conversation_members WHERE conversation_id=?1 AND user_id=?2", group, user);
}

std::expected<std::vector<std::int64_t>, sqlite_error> erase_group(sqlite_database& db, std::int64_t group, std::int64_t owner)
{
    auto recipients = query_rows(
        db,
        "SELECT user_id FROM conversation_members WHERE conversation_id=?",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        group);
    if (!recipients)
    {
        return std::unexpected(recipients.error());
    }
    if (auto e = db.exec("INSERT INTO dissolved_groups(conversation_id,owner_id) VALUES(?,?)", group, owner); e)
    {
        return std::unexpected(e);
    }
    if (auto e = db.exec(
            "UPDATE attachment_uploads SET state='discarding',touched=? WHERE conversation=? AND state<>'discarding'", epoch_milliseconds(), group);
        e)
    {
        return std::unexpected(e);
    }
    for (auto const* sql : {"UPDATE conversations SET owner_id=NULL,invite_token=NULL,pinned_message_id=NULL WHERE id=?",
                            "DELETE FROM conversation_members WHERE conversation_id=?",
                            "DELETE FROM group_join_requests WHERE conversation_id=?",
                            "DELETE FROM group_member_mutes WHERE conversation_id=?",
                            "DELETE FROM group_mutes WHERE conversation_id=?",
                            "DELETE FROM messages WHERE conversation_id=?",
                            "DELETE FROM conversations WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM attachment_uploads WHERE conversation=?1)"})
    {
        if (auto e = db.exec(sql, group); e)
        {
            return std::unexpected(e);
        }
    }
    return recipients;
}

std::expected<conversation_audience, sqlite_error> read_conversation_audience(
    sqlite_database& db, std::int64_t conversation, std::int64_t excluded_user, std::int64_t message, std::int64_t quoted_message)
{
    return query_rows(
        db,
        R"SQL(
            SELECT user_id, ?4>0 AND ?4<=visible_after FROM conversation_members
            WHERE conversation_id=?1 AND (?2=0 OR user_id<>?2) AND (?3=0 OR ?3>visible_after)
            ORDER BY user_id
        )SQL",
        [](sqlite_statement const& row) { return conversation_audience::value_type{row.column_int64(0), row.column_int64(1) != 0}; },
        conversation,
        excluded_user,
        message,
        quoted_message);
}
