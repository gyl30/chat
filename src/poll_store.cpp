#include "poll_store.hpp"

namespace
{
std::expected<chat::poll_summary, sqlite_error> read_poll_totals(sqlite_database& db, std::int64_t id, std::int64_t viewer)
{
    chat::poll_summary state;
    auto totals = for_each_row(
        db,
        R"SQL(SELECT p.revision,p.closed,o.position,o.label,count(v.user),p.anonymous,p.multiple,p.correct,p.explanation,
        (SELECT count(*) FROM poll_votes WHERE message=p.message),
        coalesce((SELECT choices FROM poll_votes WHERE message=p.message AND user=?2),0)
        FROM polls p JOIN poll_options o ON o.message=p.message
        LEFT JOIN poll_votes v ON v.message=o.message AND (v.choices & (1 << (o.position-1)))<>0
        WHERE p.message=?1 GROUP BY o.position ORDER BY o.position)SQL",
        [&state](sqlite_statement const& row)
        {
            if (state.options.empty())
            {
                state.revision = row.column_int64(0);
                state.closed = row.column_int64(1) != 0;
                state.anonymous = row.column_int64(5) != 0;
                state.multiple = row.column_int64(6) != 0;
                state.quiz = row.column_int64(7) != 0;
                state.participants = row.column_int64(9);
                state.selection = row.column_int64(10);
                state.correct = row.column_int64(7);
                state.explanation = row.column_text(8);
            }
            state.options.push_back({row.column_int64(2), row.column_int64(4), std::string(row.column_text(3))});
        },
        id,
        viewer);
    if (!totals)
    {
        return std::unexpected(totals.error());
    }
    if (state.anonymous || !state.participants)
    {
        return state;
    }
    auto recent = query_rows(
        db,
        R"SQL(SELECT u.id,u.username,u.nickname,u.avatar_revision,a.user_id IS NOT NULL
            FROM poll_votes v JOIN users u ON u.id=v.user LEFT JOIN user_avatars a ON a.user_id=u.id
            WHERE v.message=? ORDER BY v.voted_revision DESC,u.id LIMIT 3)SQL",
        [](sqlite_statement const& row)
        {
            return chat::poll_voter{row.column_int64(0),
                                    std::string(row.column_text(1)),
                                    std::string(row.column_text(2)),
                                    {row.column_int64(3), row.column_int64(4) != 0}};
        },
        id);
    if (!recent)
    {
        return std::unexpected(recent.error());
    }
    state.recent = std::move(*recent);
    return state;
}

struct poll_access
{
    std::string question;
    bool can_close;
    bool closed;
    bool anonymous;
    bool multiple;
    bool quiz;
    std::int64_t previous;
    std::int64_t count;
    std::int64_t revision;
};

std::expected<std::optional<poll_access>, sqlite_error> load_poll_access(sqlite_database& db, std::int64_t user, poll_query const& p)
{
    return query_row(
        db,
        R"SQL(SELECT m.body, m.sender_id=?1 OR c.owner_id=?1 OR own.is_admin,p.closed,
        coalesce((SELECT choices FROM poll_votes WHERE message=m.id AND user=?1),0),
        (SELECT count(*) FROM poll_options WHERE message=m.id),p.anonymous,p.multiple,p.correct,p.revision FROM readable_messages m
        JOIN polls p ON p.message=m.id JOIN conversations c ON c.id=m.conversation_id
        JOIN conversation_members own ON own.conversation_id=c.id AND own.user_id=?1
        WHERE c.id=?2 AND m.id=?3 AND NOT m.deleted AND m.id>own.visible_after)SQL",
        [](sqlite_statement const& row)
        {
            return poll_access{std::string(row.column_text(0)),
                               row.column_int64(1) != 0,
                               row.column_int64(2) != 0,
                               row.column_int64(5) != 0,
                               row.column_int64(6) != 0,
                               row.column_int64(7) != 0,
                               row.column_int64(3),
                               row.column_int64(4),
                               row.column_int64(8)};
        },
        user,
        p.conversation,
        p.message);
}

std::expected<poll_outcome, sqlite_error> list_poll_voters(sqlite_database& db, poll_query const& p, poll_access const& access)
{
    if (access.anonymous || (!access.closed && !access.previous))
    {
        return poll_rejection::kForbidden;
    }
    if (*p.choice > access.count)
    {
        return poll_rejection::kBadChoice;
    }
    int const limit = p.after.value_or(0) ? 50 : 15;
    chat::poll_voters page;
    auto listed = for_each_row(
        db,
        R"SQL(SELECT u.id,u.username,u.nickname,u.avatar_revision,a.user_id IS NOT NULL FROM poll_votes v JOIN users u ON u.id=v.user LEFT JOIN user_avatars a ON a.user_id=u.id
        WHERE v.message=? AND (v.choices & ?)<>0 AND v.user>? ORDER BY v.user LIMIT ?)SQL",
        [&](sqlite_statement const& row)
        {
            if (std::ssize(page.members) == limit)
            {
                page.next = page.members.back().id;
                return;
            }
            page.members.push_back({row.column_int64(0),
                                    std::string(row.column_text(1)),
                                    std::string(row.column_text(2)),
                                    {row.column_int64(3), row.column_int64(4) != 0}});
        },
        p.message,
        chat::poll_bit(*p.choice),
        p.after.value_or(0),
        limit + 1);
    if (!listed)
    {
        return std::unexpected(listed.error());
    }
    return page;
}

std::optional<poll_rejection> check_vote(poll_access const& access, std::int64_t choices)
{
    if (access.closed)
    {
        return poll_rejection::kClosed;
    }
    if (choices >= (1LL << access.count) || (!access.multiple && (choices & (choices - 1))))
    {
        return poll_rejection::kBadChoice;
    }
    if (access.quiz && access.previous && access.previous != choices)
    {
        return poll_rejection::kForbidden;
    }
    return std::nullopt;
}

sqlite_error write_vote(sqlite_database& db, std::int64_t user, poll_query const& p, poll_access const& access, std::int64_t choices)
{
    if (!choices)
    {
        return db.exec("DELETE FROM poll_votes WHERE message=? AND user=?", p.message, user);
    }
    return db.exec(
        "INSERT INTO poll_votes(message,user,choices,voted_revision) VALUES(?,?,?,?) "
        "ON CONFLICT(message,user) DO UPDATE SET choices=excluded.choices,voted_revision=excluded.voted_revision",
        p.message,
        user,
        choices,
        access.revision + 1);
}

sqlite_error load_poll_recipients(sqlite_database& db, poll_query const& p, poll_change& result)
{
    auto loaded = for_each_row(
        db,
        R"SQL(SELECT own.user_id, coalesce(v.choices,0)
        FROM conversation_members own LEFT JOIN poll_votes v ON v.message=?2 AND v.user=own.user_id
        WHERE own.conversation_id=?1 AND own.visible_after<?2)SQL",
        [&result](sqlite_statement const& row) { result.recipients.emplace_back(row.column_int64(0), row.column_int64(1)); },
        p.conversation,
        p.message);
    return loaded ? sqlite_error{} : std::move(loaded.error());
}

}

std::expected<chat::poll_summary, sqlite_error> read_poll_summary(sqlite_database& db, std::int64_t id, std::int64_t viewer)
{
    auto summary = read_poll_totals(db, id, viewer);
    if (summary)
    {
        project_ballot(*summary, summary->selection);
    }
    return summary;
}

void project_ballot(chat::poll_summary& summary, std::int64_t selection)
{
    summary.selection = selection;
    if (!selection && !summary.closed)
    {
        summary.recent.clear();
        summary.correct = 0;
        summary.explanation.clear();
        for (auto& option : summary.options)
        {
            option.votes = 0;
        }
    }
}

std::expected<poll_outcome, sqlite_error> access_poll(sqlite_database& db, std::int64_t user, poll_query const& p, poll_operation operation)
{
    bool const vote = operation == poll_operation::kVote, close = operation == poll_operation::kClose;
    auto tx = vote || close ? sqlite_transaction::begin_immediate(db) : sqlite_transaction::begin_read(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto access = load_poll_access(db, user, p);
    if (!access)
    {
        return std::unexpected(access.error());
    }
    if (!*access)
    {
        return poll_rejection::kUnavailable;
    }
    if (operation == poll_operation::kListVoters)
    {
        return list_poll_voters(db, p, **access);
    }
    poll_change result;
    result.state.question = (*access)->question;
    result.state.can_close = (*access)->can_close;
    auto const choices = p.choices.value_or(0);
    if (close && !result.state.can_close)
    {
        return poll_rejection::kForbidden;
    }
    if (vote)
    {
        if (auto rejected = check_vote(**access, choices))
        {
            return *rejected;
        }
        if ((*access)->previous != choices)
        {
            if (auto err = write_vote(db, user, p, **access, choices); err)
            {
                return std::unexpected(err);
            }
            result.changed = true;
        }
    }
    if (close && !(*access)->closed)
    {
        result.changed = true;
    }
    if (result.changed)
    {
        if (auto err = db.exec("UPDATE polls SET revision=revision+1,closed=? WHERE message=?", int(close), p.message); err)
        {
            return std::unexpected(err);
        }
    }
    auto summary = read_poll_totals(db, p.message, user);
    if (!summary)
    {
        return std::unexpected(summary.error());
    }
    result.state.summary = std::move(*summary);
    auto revision =
        query_row(db, "SELECT revision FROM messages WHERE id=?1", [](sqlite_statement const& row) { return row.column_int64(0); }, p.message);
    if (!revision)
    {
        return std::unexpected(revision.error());
    }
    result.revision = revision->value_or(0);
    if (result.changed)
    {
        if (auto err = load_poll_recipients(db, p, result); err)
        {
            return std::unexpected(err);
        }
    }
    if (auto err = tx->commit(); err)
    {
        return std::unexpected(err);
    }
    return result;
}
