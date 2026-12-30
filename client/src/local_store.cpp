#include "local_store.hpp"

#include <algorithm>
#include <chrono>
#include <limits>
#include <utility>

#include <sqlite3.h>

#include "diagnostic_log.hpp"
#include "rpc_payload.hpp"

namespace chat::detail
{
namespace
{
constexpr std::int64_t kNewest = std::numeric_limits<std::int64_t>::max();

std::string text_of(dom::element value) { return std::string(simdjson::minify(value)); }

std::string field_text(dom::element reply, std::string_view key)
{
    auto const value = find_field(reply, key);
    return value ? text_of(*value) : "null";
}

std::int64_t now_ms()
{
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
}
}

void local_store::report(sqlite_error const& error)
{
    diagnostics::log("layer=sdk event=local_store_failed user={} code={} text={}", user_, error.code, error.message);
    if (!std::exchange(broken_, true))
    {
        failed_();
    }
}

template <class... TArgs>
bool local_store::run(std::string_view sql, TArgs const&... args)
{
    auto error = db_.exec(sql, args...);
    if (error)
    {
        report(error);
    }
    return !error;
}

template <class... TArgs>
std::optional<std::string> local_store::value(std::string_view sql, TArgs const&... args)
{
    auto row = query_row(db_, sql, [](sqlite_statement const& item) { return std::string(item.column_text(0)); }, args...);
    if (!row)
    {
        report(row.error());
        return std::nullopt;
    }
    return std::move(*row);
}

template <class T>
std::optional<T> local_store::parse(std::string_view body)
{
    dom::element element;
    return parser_.parse(body.data(), body.size()).get(element) ? std::nullopt : read_payload<T>(element);
}

template <class T, class... TArgs>
std::vector<T> local_store::bodies(std::string_view sql, TArgs const&... args)
{
    std::vector<T> result;
    auto const read = for_each_row(
        db_,
        sql,
        [&](sqlite_statement const& row)
        {
            if (auto item = parse<T>(row.column_text(0)))
            {
                result.push_back(std::move(*item));
            }
        },
        args...);
    if (!read)
    {
        report(read.error());
    }
    return result;
}

template <class TWrite>
bool local_store::transact(TWrite write)
{
    auto transaction = sqlite_transaction::begin_immediate(db_);
    if (!transaction)
    {
        report(transaction.error());
        return false;
    }
    if (!write())
    {
        return false;
    }
    auto error = transaction->commit();
    if (error)
    {
        report(error);
    }
    return !error;
}

void local_store::open(sqlite_database const& journal)
{
    broken_ = false;
    db_ = {};
    if (!journal.is_open())
    {
        return;
    }
    auto opened = sqlite_database::open(sqlite3_db_filename(journal.native_handle(), "main"));
    if (!opened)
    {
        report(opened.error());
        return;
    }
    if (auto error = opened->exec(R"SQL(PRAGMA synchronous=NORMAL;
        CREATE TABLE IF NOT EXISTS list_cursors(
            user INTEGER PRIMARY KEY,epoch TEXT NOT NULL,revision INTEGER NOT NULL,clock_delta INTEGER NOT NULL,folders TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS stored_conversations(user INTEGER NOT NULL,id INTEGER NOT NULL,body TEXT NOT NULL,PRIMARY KEY(user,id));
        CREATE TABLE IF NOT EXISTS message_cursors(
            user INTEGER NOT NULL,conversation INTEGER NOT NULL,revision INTEGER NOT NULL,complete INTEGER NOT NULL,positions TEXT NOT NULL,
            PRIMARY KEY(user,conversation));
        CREATE TABLE IF NOT EXISTS stored_messages(
            user INTEGER NOT NULL,conversation INTEGER NOT NULL,id INTEGER NOT NULL,revision INTEGER NOT NULL,body TEXT NOT NULL,
            PRIMARY KEY(user,conversation,id));
        CREATE INDEX IF NOT EXISTS stored_message_quotes ON stored_messages(user,conversation,json_extract(body,'$.reply.id'))
            WHERE json_extract(body,'$.reply.id') IS NOT NULL;)SQL"))
    {
        report(error);
        return;
    }
    db_ = std::move(*opened);
}

void local_store::erase(std::int64_t user)
{
    if (user <= 0 || !db_.is_open())
    {
        return;
    }
    transact(
        [this, user]
        {
            return run("DELETE FROM list_cursors WHERE user=?", user) && run("DELETE FROM stored_conversations WHERE user=?", user) &&
                   run("DELETE FROM message_cursors WHERE user=?", user) && run("DELETE FROM stored_messages WHERE user=?", user);
        });
}

list_cursor local_store::cursor()
{
    if (!ready())
    {
        return {};
    }
    auto row = query_row(
        db_,
        "SELECT epoch,revision FROM list_cursors WHERE user=?",
        [](sqlite_statement const& item) { return list_cursor{std::string(item.column_text(0)), item.column_int64(1)}; },
        user_);
    if (!row)
    {
        report(row.error());
        return {};
    }
    return std::move(*row).value_or(list_cursor{});
}

conversation_update local_store::conversations()
{
    conversation_update update{.user = user_, .complete = true};
    if (!ready())
    {
        return update;
    }
    update.folders = bodies<conversation_folder>("SELECT value FROM list_cursors,json_each(folders) WHERE user=?", user_);
    update.conversations = bodies<conversation>(
        "SELECT json_set(body,'$.clock_delta',clock_delta) FROM stored_conversations JOIN list_cursors USING(user) WHERE user=?", user_);
    return update;
}

bool local_store::patch_people(dom::element people)
{
    auto const users = text_of(people);
    return run(R"SQL(UPDATE stored_conversations SET body=json_set(body,'$.last.username',value->>'$.username','$.last.nickname',value->>'$.nickname')
            FROM json_each(?2) WHERE user=?1 AND body->>'$.last.from'=value->>'$.id')SQL",
               user_,
               users) &&
           run(R"SQL(UPDATE stored_messages SET body=json_set(body,'$.username',value->>'$.username','$.nickname',value->>'$.nickname',
                '$.avatar_revision',value->>'$.avatar_revision','$.has_avatar',value->'$.has_avatar')
            FROM json_each(?2) WHERE user=?1 AND body->>'$.from'=value->>'$.id')SQL",
               user_,
               users) &&
           run(R"SQL(UPDATE stored_messages SET body=json_set(body,'$.reply.username',value->>'$.username','$.reply.nickname',value->>'$.nickname')
            FROM json_each(?2) WHERE user=?1 AND json_extract(body,'$.reply.id') IS NOT NULL AND body->>'$.reply.from'=value->>'$.id')SQL",
               user_,
               users) &&
           run(R"SQL(UPDATE stored_messages SET body=json_set(body,'$.forwarded_from',coalesce(nullif(value->>'$.nickname',''),value->>'$.username'))
            FROM json_each(?2) WHERE user=?1 AND body->>'$.forwarded_user'=value->>'$.id')SQL",
               user_,
               users);
}

void local_store::merge(dom::element reply, sync_page& page)
{
    auto const delta = page.server_time - now_ms();
    if (ready())
    {
        std::vector<conversation> merged;
        auto const saved = transact(
            [&]
            {
                for (auto const id : page.removed)
                {
                    if (!run("DELETE FROM stored_conversations WHERE user=? AND id=?", user_, id) ||
                        !run("DELETE FROM message_cursors WHERE user=? AND conversation=?", user_, id) ||
                        !run("DELETE FROM stored_messages WHERE user=? AND conversation=?", user_, id))
                    {
                        return false;
                    }
                }
                if (auto const people = find_field(reply, "people"); !page.people.empty())
                {
                    if (!patch_people(*people))
                    {
                        return false;
                    }
                    merged = bodies<conversation>(R"SQL(UPDATE stored_conversations SET body=json_set(body,
                            '$.pinned_message.username',value->>'$.username','$.pinned_message.nickname',value->>'$.nickname')
                        FROM json_each(?2) WHERE user=?1 AND body->>'$.pinned_message.from'=value->>'$.id' RETURNING body)SQL",
                                                  user_,
                                                  text_of(*people));
                }
                dom::array entries;
                if (auto const value = find_field(reply, "conversations"); !value || value->get(entries))
                {
                    return false;
                }
                for (auto const entry : entries)
                {
                    auto stored = value(R"SQL(INSERT INTO stored_conversations AS kept(user,id,body) VALUES(?1,?2,?3)
                        ON CONFLICT(user,id) DO UPDATE SET body=iif(
                            coalesce(kept.body->>'$.last.revision',0)>max(excluded.body->>'$.revision',coalesce(excluded.body->>'$.last.revision',0)),
                            json_set(excluded.body,'$.last',kept.body->'$.last','$.activity',kept.body->'$.activity','$.hidden',kept.body->'$.hidden',
                                '$.unread',kept.body->'$.unread','$.unread_mention',kept.body->'$.unread_mention'),
                            excluded.body) RETURNING body)SQL",
                                        user_,
                                        integer_field(entry, "id").value_or(0),
                                        text_of(entry));
                    auto item = stored ? parse<conversation>(*stored) : std::nullopt;
                    if (!item)
                    {
                        return false;
                    }
                    merged.push_back(std::move(*item));
                }
                return run("INSERT OR REPLACE INTO list_cursors(user,epoch,revision,clock_delta,folders) VALUES(?,?,?,?,?)",
                           user_,
                           page.epoch,
                           page.revision,
                           delta,
                           field_text(reply, "folders"));
            });
        if (saved)
        {
            page.conversations = std::move(merged);
        }
    }
    for (auto& entry : page.conversations)
    {
        entry.clock_delta = delta;
    }
}

list_change local_store::receive(dom::element body, message const& value)
{
    if (!ready() || value.id <= 0 || value.deleted || value.acknowledgement_only)
    {
        return {.incomplete = true};
    }
    auto const incoming = value.from != user_;
    auto const mentioned = incoming && (value.mention_all || std::ranges::contains(value.mentions, user_, &mention::user));
    auto entry = bodies<conversation>(R"SQL(UPDATE stored_conversations SET body=json_set(body,
            '$.last',json_set(?3,'$.text',substr(?3->>'$.text',1,256)),'$.hidden',json('false'),
            '$.activity',max(body->>'$.activity'+1,?4),'$.unread',body->>'$.unread'+?5,
            '$.unread_mention',json(iif(?6 OR body->>'$.unread_mention','true','false')))
            WHERE user=?1 AND id=?2 AND coalesce(body->>'$.last.id',0)<?3->>'$.id'
            RETURNING json_set(body,'$.clock_delta',(SELECT clock_delta FROM list_cursors WHERE user=?1)))SQL",
                                      user_,
                                      value.conversation,
                                      text_of(body),
                                      value.timestamp,
                                      int(incoming),
                                      int(mentioned));
    if (!entry.empty())
    {
        return {.entry = std::move(entry.front())};
    }
    auto const last = this->value("SELECT body->>'$.last.id' FROM stored_conversations WHERE user=? AND id=?", user_, value.conversation);
    return {.incomplete = last != std::to_string(value.id)};
}

list_change local_store::read(std::int64_t conversation, std::int64_t message)
{
    if (!ready())
    {
        return {.incomplete = true};
    }
    auto entry = bodies<chat::conversation>(R"SQL(UPDATE stored_conversations
            SET body=json_set(body,'$.unread',0,'$.unread_mention',json('false'),'$.marked_unread',json('false'))
            WHERE user=?1 AND id=?2 AND (body->>'$.unread'>0 OR body->>'$.marked_unread') AND coalesce(body->>'$.last.id',0)<=?3
            RETURNING json_set(body,'$.clock_delta',(SELECT clock_delta FROM list_cursors WHERE user=?1)))SQL",
                                            user_,
                                            conversation,
                                            message);
    if (!entry.empty())
    {
        return {.entry = std::move(entry.front())};
    }
    return {.incomplete = value("SELECT body->>'$.unread' FROM stored_conversations WHERE user=? AND id=?", user_, conversation) != "0"};
}

std::uint64_t local_store::unread(std::int64_t conversation)
{
    auto const entry = ready() ? bodies<chat::conversation>("SELECT body FROM stored_conversations WHERE user=? AND id=?", user_, conversation)
                               : std::vector<chat::conversation>{};
    return entry.empty() ? 0 : entry.front().unread;
}

std::vector<std::int64_t> local_store::outdated()
{
    if (!ready())
    {
        return {};
    }
    auto rows = query_rows(
        db_,
        R"SQL(SELECT id FROM (SELECT id,body->>'$.revision' AS revision,body->>'$.activity' AS activity FROM stored_conversations
                WHERE user=?1 AND NOT body->>'$.hidden' ORDER BY activity DESC,id DESC LIMIT 20) recent
            JOIN message_cursors known ON known.user=?1 AND known.conversation=recent.id
            WHERE recent.revision>known.revision ORDER BY activity DESC,id DESC)SQL",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        user_);
    if (!rows)
    {
        report(rows.error());
        return {};
    }
    return std::move(*rows);
}

message_span local_store::span(std::int64_t conversation)
{
    if (!ready())
    {
        return {};
    }
    auto row = query_row(
        db_,
        R"SQL(SELECT revision,complete,(SELECT coalesce(min(id),0) FROM stored_messages WHERE user=?1 AND conversation=?2),
                (SELECT coalesce(max(id),0) FROM stored_messages WHERE user=?1 AND conversation=?2)
            FROM message_cursors WHERE user=?1 AND conversation=?2)SQL",
        [](sqlite_statement const& item) { return message_span{item.column_int64(0), item.column_int64(2), item.column_int64(3), item.column_int64(1) != 0}; },
        user_,
        conversation);
    if (!row)
    {
        report(row.error());
        return {};
    }
    return row->value_or(message_span{});
}

bool local_store::upsert(dom::element body, message const& value)
{
    return run(R"SQL(INSERT INTO stored_messages(user,conversation,id,revision,body) VALUES(?,?,?,?,?)
            ON CONFLICT(user,conversation,id) DO UPDATE SET revision=excluded.revision,body=excluded.body
            WHERE excluded.revision>=stored_messages.revision)SQL",
               user_,
               value.conversation,
               value.id,
               integer_field(body, "revision").value_or(0),
               text_of(body)) &&
           (!value.reply || run(R"SQL(UPDATE stored_messages AS quoting SET body=json_set(quoting.body,'$.reply.text',substr(quoted.body->>'$.text',1,160),
                    '$.reply.edited_at',quoted.body->>'$.edited_at','$.reply.deleted',quoted.body->'$.deleted')
                FROM stored_messages AS quoted
                WHERE quoting.user=?1 AND quoting.conversation=?2 AND quoting.id=?3 AND quoted.user=?1 AND quoted.conversation=?2 AND quoted.id=?4
                    AND NOT quoting.body->>'$.reply.deleted' AND (quoted.body->>'$.deleted'
                        OR coalesce(quoted.body->>'$.edited_at',0)>coalesce(quoting.body->>'$.reply.edited_at',0)))SQL",
                                user_,
                                value.conversation,
                                value.id,
                                value.reply->id));
}

bool local_store::patch_quotes(message const& value)
{
    if (!value.deleted && !value.edited_at)
    {
        return true;
    }
    return run(R"SQL(UPDATE stored_messages
            SET body=json_set(body,'$.reply.text',substr(?4,1,160),'$.reply.edited_at',?5,'$.reply.deleted',json(iif(?6,'true','false')))
            WHERE user=?1 AND conversation=?2 AND json_extract(body,'$.reply.id')=?3 AND NOT body->>'$.reply.deleted'
                AND (?6 OR coalesce(body->>'$.reply.edited_at',0)<?5))SQL",
               user_,
               value.conversation,
               value.id,
               value.text,
               value.edited_at,
               int(value.deleted));
}

bool local_store::drop_through(std::int64_t conversation, std::int64_t floor)
{
    return run(R"SQL(UPDATE message_cursors SET complete=1 WHERE user=?1 AND conversation=?2
            AND EXISTS(SELECT 1 FROM stored_messages WHERE user=?1 AND conversation=?2 AND id<=?3))SQL",
               user_,
               conversation,
               floor) &&
           run("DELETE FROM stored_messages WHERE user=? AND conversation=? AND id<=?", user_, conversation, floor) &&
           run("UPDATE stored_messages SET body=json_set(body,'$.reply',NULL) WHERE user=? AND conversation=? AND json_extract(body,'$.reply.id')<=?",
               user_,
               conversation,
               floor);
}

merge_result local_store::merge(std::int64_t conversation, std::int64_t since, dom::element reply, messages_result const& page)
{
    if (!ready())
    {
        return merge_result::kFailed;
    }
    auto const known = span(conversation);
    auto const revision = integer_field(reply, "revision").value_or(0);
    if (!page.reset && since > known.revision)
    {
        return merge_result::kOutdated;
    }
    if (revision < known.revision && since <= revision)
    {
        return merge_result::kMerged;
    }
    dom::array messages;
    if (auto const value = find_field(reply, "messages"); !value || value->get(messages) || messages.size() != page.messages.size())
    {
        return merge_result::kFailed;
    }
    auto const saved = transact(
        [&]
        {
            auto complete = known.complete;
            if (page.reset)
            {
                complete = !page.has_more;
                if (!run("DELETE FROM stored_messages WHERE user=? AND conversation=? AND (revision<=? OR id<?)",
                         user_,
                         conversation,
                         since > revision ? kNewest : revision,
                         page.has_more && !page.messages.empty() ? page.messages.front().id : 0))
                {
                    return false;
                }
            }
            auto item = page.messages.begin();
            for (auto const body : messages)
            {
                auto const& value = *item++;
                if (((page.reset || complete || value.id >= known.oldest) && !upsert(body, value)) || !patch_quotes(value))
                {
                    return false;
                }
            }
            return run("INSERT OR REPLACE INTO message_cursors(user,conversation,revision,complete,positions) VALUES(?,?,?,?,?)",
                       user_,
                       conversation,
                       revision,
                       int(complete),
                       field_text(reply, "read_positions")) &&
                   drop_through(conversation, page.visible_after);
        });
    return saved ? merge_result::kMerged : merge_result::kFailed;
}

void local_store::prepend(std::int64_t conversation, std::int64_t before, dom::element reply, messages_result const& page)
{
    auto const known = span(conversation);
    dom::array messages;
    if (known.complete || !known.reaches(before) || find_field(reply, "messages")->get(messages))
    {
        return;
    }
    transact(
        [&]
        {
            auto item = page.messages.begin();
            for (auto const body : messages)
            {
                if (!upsert(body, *item++))
                {
                    return false;
                }
            }
            return page.has_more || run("UPDATE message_cursors SET complete=1 WHERE user=? AND conversation=?", user_, conversation);
        });
}

void local_store::store(dom::element body, message const& value)
{
    auto const known = span(value.conversation);
    if (known.revision == 0 || value.acknowledgement_only)
    {
        return;
    }
    transact([&] { return ((!known.complete && value.id < known.oldest) || upsert(body, value)) && patch_quotes(value); });
}

void local_store::set_reactions(std::int64_t conversation, std::int64_t message, std::int64_t revision, dom::element reactions)
{
    if (ready())
    {
        run(R"SQL(UPDATE stored_messages SET body=json_set(body,'$.reactions',json(?4),'$.reaction_revision',?5)
            WHERE user=?1 AND conversation=?2 AND id=?3 AND coalesce(body->>'$.reaction_revision',0)<?5)SQL",
            user_,
            conversation,
            message,
            text_of(reactions),
            revision);
    }
}

void local_store::set_poll(std::int64_t conversation, std::int64_t message, dom::element summary, bool own)
{
    if (ready())
    {
        run(R"SQL(UPDATE stored_messages SET body=json_set(body,'$.poll',json_patch(body->'$.poll',iif(?5,?4,json_remove(?4,'$.selection'))))
            WHERE user=?1 AND conversation=?2 AND id=?3 AND body->>'$.poll.revision'<?4->>'$.revision')SQL",
            user_,
            conversation,
            message,
            text_of(summary),
            int(own));
    }
}

void local_store::set_read(std::int64_t conversation, std::int64_t user, std::int64_t message)
{
    if (ready())
    {
        run(R"SQL(UPDATE message_cursors SET positions=(SELECT json_group_array(json_object('user',value->>'$.user',
                'message',iif(value->>'$.user'=?3,max(value->>'$.message',?4),value->>'$.message'))) FROM json_each(positions))
            WHERE user=?1 AND conversation=?2)SQL",
            user_,
            conversation,
            user,
            message);
    }
}

void local_store::discard_through(std::int64_t conversation, std::int64_t floor)
{
    if (ready())
    {
        transact([&] { return drop_through(conversation, floor); });
    }
}

std::optional<std::int64_t> local_store::first_unread(std::int64_t conversation)
{
    if (!ready())
    {
        return std::nullopt;
    }
    auto row = query_row(
        db_,
        R"SQL(SELECT id FROM stored_messages WHERE user=?1 AND conversation=?2
            AND id>(SELECT value->>'$.message' FROM message_cursors,json_each(positions)
                WHERE user=?1 AND conversation=?2 AND value->>'$.user'=?1)
            AND body->>'$.from'<>?1 AND NOT body->>'$.deleted' ORDER BY id LIMIT 1)SQL",
        [](sqlite_statement const& item) { return item.column_int64(0); },
        user_,
        conversation);
    if (!row)
    {
        report(row.error());
        return std::nullopt;
    }
    return *row;
}

messages_result local_store::page(std::int64_t conversation, std::vector<message> messages)
{
    auto const known = span(conversation);
    messages_result result;
    result.local = true;
    result.has_more = !known.complete || (!messages.empty() && messages.front().id > known.oldest);
    result.has_newer = !messages.empty() && messages.back().id < known.newest;
    result.messages = std::move(messages);
    result.read_positions =
        bodies<read_position>("SELECT value FROM message_cursors,json_each(positions) WHERE user=? AND conversation=?", user_, conversation);
    return result;
}

messages_result local_store::window(std::int64_t conversation, std::int64_t anchor)
{
    return page(conversation, bodies<message>(R"SQL(SELECT body FROM stored_messages WHERE user=?1 AND conversation=?2 AND id>=min(
            coalesce((SELECT id FROM stored_messages WHERE user=?1 AND conversation=?2 ORDER BY id DESC LIMIT 1 OFFSET 49),0),
            coalesce((SELECT id FROM stored_messages WHERE user=?1 AND conversation=?2 AND id<?3 ORDER BY id DESC LIMIT 1 OFFSET 24),0))
            ORDER BY id LIMIT 100)SQL",
                                              user_,
                                              conversation,
                                              anchor > 0 ? anchor : kNewest));
}

messages_result local_store::before(std::int64_t conversation, std::int64_t id)
{
    auto messages = bodies<message>("SELECT body FROM stored_messages WHERE user=? AND conversation=? AND id<? ORDER BY id DESC LIMIT 50",
                                    user_,
                                    conversation,
                                    id);
    std::ranges::reverse(messages);
    return page(conversation, std::move(messages));
}

messages_result local_store::after(std::int64_t conversation, std::int64_t id)
{
    return page(conversation,
                bodies<message>("SELECT body FROM stored_messages WHERE user=? AND conversation=? AND id>? ORDER BY id", user_, conversation, id));
}
}
