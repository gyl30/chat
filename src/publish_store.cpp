#include <sqlite3.h>
#include "publish_store.hpp"
#include "login_session_store.hpp"
#include "message_store.hpp"
#include "timestamp.hpp"

std::expected<key_result, sqlite_error> manage_publish_keys(sqlite_database& db, std::int64_t user, std::int64_t channel,
                                                            std::string const& name, std::int64_t revoke)
{
    auto owner = row_exists(db, "SELECT 1 FROM conversations WHERE id=? AND kind='channel' AND owner_id=?", channel, user);
    if (!owner)
        return std::unexpected(owner.error());
    if (!*owner)
        return std::monostate{};
    if (revoke > 0)
    {
        if (auto error = db.exec("DELETE FROM channel_publish_keys WHERE id=? AND conversation=? AND owner=?", revoke, channel, user); error)
            return std::unexpected(error);
        return db.changes() > 0;
    }
    if (!name.empty())
    {
        auto random = new_login_token();
        if (!random)
            return std::unexpected(sqlite_error{SQLITE_ERROR, "publish token generation failed"});
        auto token = "chat_pub_" + *random;
        auto now = epoch_milliseconds();
        if (auto error = db.exec("INSERT INTO channel_publish_keys(conversation,owner,name,digest,created_at) "
                                 "SELECT ?1,?2,?3,?4,?5 WHERE (SELECT count(*) FROM channel_publish_keys WHERE conversation=?1)<32",
                                 channel, user, name, login_digest(token), now);
            error)
            return std::unexpected(error);
        if (!db.changes())
            return std::monostate{};
        return publish_key_created{db.last_insert_rowid(), name, std::move(token), now};
    }
    auto rows = query_rows(
        db, "SELECT id,name,created_at,coalesce(last_used_at,0) FROM channel_publish_keys WHERE conversation=? AND owner=? ORDER BY id DESC",
        [](sqlite_statement const& row) {
            return publish_key_info{row.column_int64(0), std::string(row.column_text(1)), row.column_int64(2), row.column_int64(3)};
        },
        channel, user);
    if (!rows)
        return std::unexpected(rows.error());
    return publish_key_list{std::move(*rows)};
}

post_outcome check_publication(sqlite_database& db, channel_post& post)
{
    auto key = query_row(
        db,
        "SELECT k.id,k.owner FROM channel_publish_keys k JOIN conversations c ON c.id=k.conversation "
        "JOIN users u ON u.id=k.owner WHERE c.kind='channel' AND c.owner_id=k.owner AND u.deleted_at IS NULL AND c.id=? AND k.digest=?",
        [](sqlite_statement const& r) { return std::pair{r.column_int64(0), r.column_int64(1)}; }, post.conversation, post.digest);
    if (!key)
        return std::unexpected(key.error());
    if (!*key)
        return post_result{401};
    post.key_id = (**key).first;
    post.sender = (**key).second;
    if (post.fingerprint.empty())
        return post_result{};
    if (!post.request_id.empty())
    {
        auto found = query_row(
            db, "SELECT message_id,fingerprint FROM channel_publications WHERE key_id=? AND request_id=?",
            [](sqlite_statement const& row) { return std::pair{row.column_int64(0), std::string(row.column_text(1))}; }, post.key_id,
            post.request_id);
        if (!found)
            return std::unexpected(found.error());
        if (*found)
            return (**found).second == post.fingerprint ? post_result{200, (**found).first} : post_result{409};
    }
    auto limited = row_exists(db, "SELECT 1 FROM channel_publications WHERE key_id=? AND created_at>? LIMIT 1 OFFSET 59", post.key_id,
                              epoch_milliseconds() - 60000);
    if (!limited)
        return std::unexpected(limited.error());
    if (*limited)
        return post_result{429};
    if (post.reply_to)
    {
        auto valid =
            row_exists(db,
                       "SELECT 1 FROM messages m JOIN conversation_members own ON own.conversation_id=m.conversation_id AND own.user_id=? "
                       "WHERE m.id=? AND m.conversation_id=? AND m.id>own.visible_after AND NOT m.deleted",
                       post.sender, *post.reply_to, post.conversation);
        if (!valid)
            return std::unexpected(valid.error());
        if (!*valid)
            return post_result{400};
    }
    return post_result{};
}

post_outcome save_publication(sqlite_database& db, channel_post& post, multipart_upload const* upload)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
        return std::unexpected(transaction.error());
    auto preflight = check_publication(db, post);
    if (!preflight || preflight->status)
        return preflight;
    message_to_write input{post.sender, post.conversation, post.client_id, post.text, post.reply_to};
    input.markdown = post.markdown;
    if (upload)
    {
        auto registered = register_uploaded_file(db, upload->id);
        if (!registered)
            return std::unexpected(registered.error());
        if (!*registered)
            return post_result{503};
        input.text = upload->filename;
        if (post.caption)
            input.caption = *post.caption;
    }
    auto sent = insert_message(db, input, upload ? std::string_view(upload->key) : std::string_view{});
    if (!sent)
        return std::unexpected(sent.error());
    auto const* message = std::get_if<message_write>(&*sent);
    if (!message || !message->inserted)
        return post_result{400};
    auto id = message->id;
    auto stored = read_message(db, post.sender, post.conversation, id);
    if (!stored)
        return std::unexpected(stored.error());
    post_result result{200, id};
    if (!*stored || result.notification.serialize("message", make_message_payload(**stored, true)) || result.notification.json.size() > 65536)
        return post_result{400};
    auto users = read_conversation_audience(db, post.conversation, 0, id, result.notification.quote.id);
    if (!users)
        return std::unexpected(users.error());
    result.audience = std::move(*users);
    auto now = epoch_milliseconds();
    if (auto error =
            db.exec("INSERT INTO channel_publications(key_id,request_id,fingerprint,message_id,created_at) VALUES(?,nullif(?,''),?,?,?)",
                    post.key_id, post.request_id, post.fingerprint, id, now);
        error)
        return std::unexpected(error);
    if (auto error = db.exec("UPDATE channel_publish_keys SET last_used_at=? WHERE id=?", now, post.key_id); error)
        return std::unexpected(error);
    if (auto error = transaction->commit(); error)
        return std::unexpected(error);
    return result;
}
