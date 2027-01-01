#include "group_access_store.hpp"

#include <sqlite3.h>
#include <chat/invite.hpp>

#include "timestamp.hpp"

namespace
{
using result_type = std::expected<std::variant<chat::group_governance, group_member_rejection>, sqlite_error>;

bool valid(chat::group_management const& r)
{
    if (r.action == "inspect")
    {
        return !r.user && r.token.empty() && !r.seconds && !r.max_uses && r.before >= 0;
    }
    if (r.before)
    {
        return false;
    }
    if (r.action == "issue")
    {
        return !r.user && r.token.empty() && r.seconds > 0 && r.seconds <= 2592000 && r.max_uses > 0 && r.max_uses <= 10000;
    }
    if (r.seconds || r.max_uses)
    {
        return false;
    }
    if (r.action == "revoke")
    {
        return !r.user && chat::valid_invite_token(r.token);
    }
    return (r.action == "ban" || r.action == "unban") && r.user > 0 && r.token.empty();
}

std::expected<std::string, sqlite_error> issue(sqlite_database& db, chat::group_management const& r)
{
    auto const now = epoch_milliseconds();
    if (auto error = db.exec("DELETE FROM group_invites WHERE conversation_id=? AND expires_at<=?", r.conversation, now); error)
    {
        return std::unexpected(std::move(error));
    }
    auto full = query_row(
        db, "SELECT count(*)>=50 FROM group_invites WHERE conversation_id=?", [](sqlite_statement const& row) { return row.column_int64(0) != 0; },
        r.conversation);
    if (!full)
    {
        return std::unexpected(std::move(full.error()));
    }
    if (full->value_or(false))
    {
        return std::string{};
    }
    for (int i = 0; i < 5; ++i)
    {
        auto code = make_invite();
        if (!code)
        {
            return std::unexpected(std::move(code.error()));
        }
        if (auto error = db.exec("INSERT OR IGNORE INTO group_invites(token,conversation_id,expires_at,max_uses) "
                                 "SELECT ?1,?2,?3,?4 WHERE NOT EXISTS(SELECT 1 FROM conversations WHERE invite_token=?1)",
                                 *code, r.conversation, now + r.seconds * 1000, r.max_uses);
            error)
        {
            return std::unexpected(std::move(error));
        }
        if (db.changes())
        {
            return code;
        }
    }
    return std::unexpected(sqlite_error{SQLITE_CONSTRAINT_UNIQUE, "could not allocate a new invite code"});
}

sqlite_error snapshot(sqlite_database& db, chat::group_management const& r, chat::group_governance& result)
{
    auto invites = query_rows(
        db, "SELECT token,expires_at,max_uses,uses FROM active_group_invites WHERE conversation_id=? ORDER BY expires_at,token",
        [](sqlite_statement const& row) {
            return chat::limited_group_invite{std::string(row.column_text(0)), row.column_int64(1), row.column_int64(2), row.column_int64(3)};
        },
        r.conversation);
    if (!invites)
    {
        return invites.error();
    }
    result.invites = std::move(*invites);
    auto bans = query_rows(
        db,
        "SELECT user_id,username FROM group_bans JOIN users ON id=user_id WHERE conversation_id=?1 AND (?2=0 OR user_id<?2) ORDER BY user_id DESC "
        "LIMIT 51",
        [](sqlite_statement const& row) { return chat::group_ban{row.column_int64(0), std::string(row.column_text(1))}; }, r.conversation, r.before);
    if (!bans)
    {
        return bans.error();
    }
    result.bans = std::move(*bans);
    if (result.bans.size() > 50)
    {
        result.bans.pop_back();
        result.next = result.bans.back().user;
    }
    auto events = query_rows(
        db, "SELECT actor,action,coalesce(target,0),created_at FROM group_audit WHERE conversation_id=? ORDER BY id DESC LIMIT 50",
        [](sqlite_statement const& row) {
            return chat::group_audit_event{row.column_int64(0), std::string(row.column_text(1)), row.column_int64(2), row.column_int64(3)};
        },
        r.conversation);
    if (!events)
    {
        return events.error();
    }
    result.events = std::move(*events);
    return {};
}
}

result_type manage_group(sqlite_database& db, std::int64_t actor, chat::group_management const& r)
{
    using enum group_member_rejection;
    if (!valid(r))
    {
        return kInvalidTarget;
    }
    auto const group = r.conversation;
    auto tx = r.action == "inspect" ? sqlite_transaction::begin_read(db) : sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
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
    chat::group_governance result;
    if (r.action == "issue")
    {
        auto code = issue(db, r);
        if (!code)
        {
            return std::unexpected(std::move(code.error()));
        }
        if (code->empty())
        {
            return kPermissionDenied;
        }
        result.issued = std::move(*code);
        result.changed = true;
    }
    else if (r.action == "ban")
    {
        auto role = read_group_role(db, group, r.user);
        if (!role)
        {
            return std::unexpected(std::move(role.error()));
        }
        if (*role != chat::member_role::kMember)
        {
            return kPermissionDenied;
        }
        if (auto error = db.exec("INSERT INTO group_bans(conversation_id,user_id) VALUES(?,?)", group, r.user); error)
        {
            return std::unexpected(std::move(error));
        }
        if (auto error = remove_group_membership(db, group, r.user); error)
        {
            return std::unexpected(std::move(error));
        }
        result.changed = true;
    }
    else if (r.action != "inspect")
    {
        auto error = r.action == "unban" ? db.exec("DELETE FROM group_bans WHERE conversation_id=? AND user_id=?", group, r.user)
                                         : db.exec("DELETE FROM group_invites WHERE conversation_id=? AND token=?", group, r.token);
        if (error)
        {
            return std::unexpected(std::move(error));
        }
        result.changed = db.changes() != 0;
    }
    if (result.changed)
    {
        if (auto error = audit_group(db, group, actor, r.action, r.user); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = snapshot(db, r, result); error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}
