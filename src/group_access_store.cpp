#include "group_access_store.hpp"

#include <array>
#include <utility>

#include <openssl/rand.h>
#include <sqlite3.h>

#include <chat/invite.hpp>

#include "timestamp.hpp"

namespace
{
template <class... TArgs>
std::expected<bool, sqlite_error> write(sqlite_database& db, std::string_view sql, TArgs const&... args)
{
    if (auto error = db.exec(sql, args...); error)
    {
        return std::unexpected(std::move(error));
    }
    return db.changes() != 0;
}

constexpr std::string_view kJoinGroup = R"SQL(
    INSERT INTO conversation_members(conversation_id,user_id,joined_message_id)
    VALUES(?1,?2,(SELECT coalesce(max(id),0) FROM messages WHERE conversation_id=?1))
    ON CONFLICT(conversation_id,user_id) DO NOTHING
)SQL";
constexpr std::string_view kConsumeRequest = "DELETE FROM group_join_requests WHERE conversation_id=?1 AND user_id=?2";

}

std::expected<std::string, sqlite_error> make_invite()
{
    std::string token;
    constexpr auto kAlphabet = chat::kInviteCodeAlphabet;
    constexpr auto kLimit = 256 - 256 % kAlphabet.size();
    while (token.size() < chat::kInviteCodeLength)
    {
        std::array<unsigned char, 16> bytes;
        if (RAND_bytes(bytes.data(), bytes.size()) != 1)
        {
            return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot generate invite code"});
        }
        for (auto const byte : bytes)
        {
            if (byte < kLimit && token.size() < chat::kInviteCodeLength)
            {
                token.push_back(kAlphabet[byte % kAlphabet.size()]);
            }
        }
    }
    return token;
}

std::expected<std::variant<group_invite_change, group_member_rejection>, sqlite_error> change_group_invite(sqlite_database& db,
                                                                                                           std::int64_t group,
                                                                                                           std::int64_t actor,
                                                                                                           invite_action action)
{
    auto tx = action == invite_action::kInspect ? sqlite_transaction::begin_read(db) : sqlite_transaction::begin_immediate(db);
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

    auto current = query_row(
        db,
        "SELECT invite_token FROM conversations WHERE id=?1",
        [](sqlite_statement const& row) { return row.column_is_null(0) ? std::nullopt : std::optional<std::string>(row.column_text(0)); },
        group);
    if (!current)
    {
        return std::unexpected(std::move(current.error()));
    }
    group_invite_change result;
    if (*current)
    {
        result.token = std::move(**current);
    }
    if (action == invite_action::kCreate && !result.token)
    {
        for (int attempt = 0; attempt < 5 && !result.token; ++attempt)
        {
            auto candidate = make_invite();
            if (!candidate)
            {
                return std::unexpected(std::move(candidate.error()));
            }
            auto stored = write(
                db, "UPDATE OR IGNORE conversations SET invite_token=?2 WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM group_invites WHERE token=?2)",
                group, *candidate);
            if (!stored)
            {
                return std::unexpected(std::move(stored.error()));
            }
            if (*stored)
            {
                result = {std::move(*candidate), true};
            }
        }
        if (!result.token)
        {
            return std::unexpected(sqlite_error{SQLITE_CONSTRAINT_UNIQUE, "could not allocate a new invite code"});
        }
    }
    else if (action == invite_action::kRevoke && result.token)
    {
        auto removed = write(db, "UPDATE conversations SET invite_token=NULL WHERE id=?1", group);
        if (!removed)
        {
            return std::unexpected(std::move(removed.error()));
        }
        result = {std::nullopt, *removed};
    }
    if (result.changed)
    {
        if (auto error = audit_group(db, group, actor, result.token ? "create_group_invite" : "revoke_group_invite"); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}

std::expected<std::optional<group_join_change>, sqlite_error> join_with_invite(sqlite_database& db, std::int64_t actor, std::string_view token)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(std::move(tx.error()));
    }
    struct invited_group
    {
        group_join_change change;
        bool approval, member;
    };
    auto found = query_row(
        db,
        R"SQL(
            SELECT id,title,join_approval,
                (SELECT count(*) FROM conversation_members WHERE conversation_id=c.id),
                EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=c.id AND user_id=?2)
            FROM conversations c JOIN available_group_tokens t ON t.conversation_id=c.id
            WHERE kind='group' AND c.owner_id IS NOT NULL AND t.token=?1
            AND NOT EXISTS(SELECT 1 FROM group_bans WHERE conversation_id=c.id AND user_id=?2)
        )SQL",
        [](sqlite_statement const& row) {
            invited_group value{};
            value.change.result.conversation = row.column_int64(0);
            value.change.result.title = row.column_text(1);
            value.change.result.member_count = row.column_int64(3);
            value.approval = row.column_int64(2) != 0;
            value.member = row.column_int64(4) != 0;
            return value;
        },
        token, actor);
    if (!found)
    {
        return std::unexpected(std::move(found.error()));
    }
    if (!*found)
    {
        return std::nullopt;
    }
    auto [result, approval, member] = std::move(**found);
    if (member)
    {
        return result;
    }
    auto const id = result.result.conversation;
    if (approval)
    {
        auto const now = epoch_milliseconds();
        auto requested = write(db,
                               R"SQL(
            INSERT INTO group_join_requests(conversation_id,user_id,created_at) VALUES(?1,?2,?3)
            ON CONFLICT(conversation_id,user_id) DO NOTHING
        )SQL",
                               id,
                               actor,
                               now);
        if (!requested)
        {
            return std::unexpected(std::move(requested.error()));
        }
        if (auto error = db.exec("DELETE FROM group_invite_claims WHERE conversation_id=? AND user_id=?", id, actor); error)
        {
            return std::unexpected(std::move(error));
        }
        if (auto error = db.exec("INSERT INTO group_invite_claims SELECT ?1,?2,token FROM group_invites WHERE conversation_id=?1 AND token=?3", id,
                                 actor, token);
            error)
        {
            return std::unexpected(std::move(error));
        }
        result.result.state = chat::group_join_state::kPending;
        result.request_changed = *requested;
    }
    else
    {
        auto joined = write(db, kJoinGroup, id, actor);
        if (!joined)
        {
            return std::unexpected(std::move(joined.error()));
        }
        auto cleared = write(db, kConsumeRequest, id, actor);
        if (!cleared)
        {
            return std::unexpected(std::move(cleared.error()));
        }
        if (auto error = db.exec("UPDATE group_invites SET uses=uses+1 WHERE token=?", token); error)
        {
            return std::unexpected(std::move(error));
        }
        result.result.state = chat::group_join_state::kJoined;
        result.result.member_count += 1;
        result.request_changed = *cleared;
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_join_approval(sqlite_database& db,
                                                                                                std::int64_t group,
                                                                                                std::int64_t actor,
                                                                                                bool required)
{
    auto tx = sqlite_transaction::begin_immediate(db);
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
    auto updated = write(db, "UPDATE conversations SET join_approval=?2 WHERE id=?1 AND join_approval<>?2", group, static_cast<int>(required));
    if (!updated)
    {
        return std::unexpected(std::move(updated.error()));
    }
    if (*updated)
    {
        if (auto error = audit_group(db, group, actor, required ? "require_approval" : "open_join"); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return *updated;
}

std::expected<std::variant<chat::group_join_requests_result, group_member_rejection>, sqlite_error> read_group_join_requests(
    sqlite_database& db, std::int64_t group, std::int64_t actor, std::optional<std::int64_t> before)
{
    auto tx = sqlite_transaction::begin_read(db);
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
    chat::group_join_requests_result result;
    auto page = for_each_row(
        db,
        R"SQL(
        SELECT u.id,u.username,u.avatar_revision,a.user_id IS NOT NULL,r.created_at,u.nickname
        FROM active_group_requests r JOIN users u ON u.id=r.user_id
        LEFT JOIN user_avatars a ON a.user_id=u.id
        WHERE r.conversation_id=?1 AND r.user_id<=coalesce(?2-1,9223372036854775807) ORDER BY r.user_id DESC LIMIT 51
    )SQL",
        [&result](sqlite_statement const& row) {
            if (result.requests.size() == 50)
            {
                result.next = result.requests.back().applicant.id;
                return;
            }
            result.requests.push_back({{row.column_int64(0),
                                        std::string(row.column_text(1)),
                                        {row.column_int64(2), row.column_int64(3) != 0},
                                        std::string(row.column_text(5))},
                                       row.column_int64(4)});
        },
        group, before);
    if (!page)
    {
        return std::unexpected(std::move(page.error()));
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> respond_to_group_join_request(
    sqlite_database& db, std::int64_t group, std::int64_t actor, std::int64_t applicant, bool accept)
{
    auto tx = sqlite_transaction::begin_immediate(db);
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
    auto claim = query_row(
        db, "SELECT coalesce(token,'') FROM active_group_requests WHERE conversation_id=? AND user_id=?",
        [](sqlite_statement const& row) { return std::string(row.column_text(0)); }, group, applicant);
    if (!claim)
    {
        return std::unexpected(std::move(claim.error()));
    }
    if (!*claim)
    {
        return false;
    }
    auto removed = write(db, kConsumeRequest, group, applicant);
    if (!removed)
    {
        return std::unexpected(std::move(removed.error()));
    }
    if (*removed && accept)
    {
        auto joined = write(db, kJoinGroup, group, applicant);
        if (!joined)
        {
            return std::unexpected(std::move(joined.error()));
        }
        if (auto error = db.exec("UPDATE group_invites SET uses=uses+1 WHERE token=?", **claim); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = audit_group(db, group, actor, accept ? "accept" : "reject", applicant); error)
    {
        return std::unexpected(std::move(error));
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    return *removed;
}

std::expected<std::vector<std::int64_t>, sqlite_error> read_join_request_audience(sqlite_database& db,
                                                                                  std::int64_t conversation,
                                                                                  std::int64_t user,
                                                                                  std::string_view state)
{
    return query_rows(
        db,
        R"SQL(
        WITH current AS (
            SELECT EXISTS(SELECT 1 FROM group_join_requests WHERE conversation_id=?1 AND user_id=?2) AS pending,
                   EXISTS(SELECT 1 FROM conversation_members WHERE conversation_id=?1 AND user_id=?2) AS member
        ), recipients AS (
            SELECT m.user_id FROM conversation_members m JOIN conversations c ON c.id=m.conversation_id
            WHERE c.id=?1 AND (m.is_admin OR m.user_id=c.owner_id)
            UNION SELECT ?2
        )
        SELECT user_id FROM recipients,current WHERE
          CASE ?3 WHEN 'pending' THEN pending WHEN 'accepted' THEN member ELSE NOT pending AND NOT member END
    )SQL",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        conversation,
        user,
        state);
}
