#include <sqlite3.h>
#include "publish_store.hpp"
#include <chat/typing.hpp>
#include "bot_store.hpp"
#include "server_sql.hpp"
#include "message_changes.hpp"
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

post_outcome save_agent_state(sqlite_database& db, channel_post const& post)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
        return std::unexpected(tx.error());
    auto identity = lookup_bot(db, post.digest);
    if (!identity)
        return std::unexpected(identity.error());
    if (!*identity)
        return post_result{401};
    if (!(**identity).bot.can_receive)
        return post_result{403};
    if (auto error = db.exec(kSaveAgent, (**identity).key_id, post.text); error)
        return std::unexpected(error);
    if (!db.changes())
        return post_result{400};
    if (auto error = tx->commit(); error)
        return std::unexpected(error);
    return post_result{200};
}

post_outcome check_publication(sqlite_database& db, channel_post& post)
{
    std::optional<bot_identity> identity;
    if (post.target == publish_target::kChannel)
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
    }
    else
    {
        auto found = lookup_bot(db, post.digest);
        if (!found)
            return std::unexpected(found.error());
        if (!*found)
            return post_result{401};
        identity = std::move(*found);
        post.key_id = identity->key_id;
        if (!post.conversation)
            post.conversation = identity->bot.conversation;
        bool const upload = post.target == publish_target::kPhoto || post.target == publish_target::kDocument;
        auto actor = query_row(db, kBotTarget, [](sqlite_statement const& row) { return row.column_int64(0); },
                               post.key_id, post.conversation, int(upload), post.edit_id, int(post.target == publish_target::kTyping));
        if (!actor)
            return std::unexpected(actor.error());
        if (!*actor)
            return post_result{403};
        post.sender = **actor;
    }
    if (!post.fingerprint.empty() && !post.request_id.empty())
    {
        auto found = query_row(
            db, "SELECT p.message_id,CASE WHEN m.conversation_id=? THEN p.fingerprint ELSE '' END FROM channel_publications p "
                "JOIN messages m ON m.id=p.message_id WHERE p.key_id=? AND p.request_id=?",
            [](sqlite_statement const& row) { return std::pair{row.column_int64(0), std::string(row.column_text(1))}; }, post.conversation, post.key_id,
            post.request_id);
        if (!found)
            return std::unexpected(found.error());
        if (*found)
            return (**found).second == post.fingerprint ? post_result{200, (**found).first} : post_result{409};
    }
    if (identity && (post.typing || post.edit_id || !post.fingerprint.empty()))
    {
        auto allowed = can_send_to_conversation(db, post.conversation, post.sender);
        if (!allowed)
            return std::unexpected(allowed.error());
        if (*allowed != send_access::kAllowed)
            return post_result{403};
        if (post.typing)
        {
            post_result event{200};
            chat::typing_event typing{post.conversation, post.sender, identity->username, *post.typing};
            if (json_rpc_notification("typing", typing).get(event.notification.json))
                return post_result{503};
            auto audience = read_conversation_audience(db, post.conversation, post.sender, 0, 0);
            if (!audience)
                return std::unexpected(audience.error());
            event.audience = std::move(*audience);
            return event;
        }
    }
    if (post.fingerprint.empty())
        return post_result{};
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
    if (post.target == publish_target::kEdit)
    {
        auto change = change_message_body(db, post.sender, post.conversation, post.edit_id, post.text, post.edit_markdown);
        if (!change)
            return std::unexpected(change.error());
        auto const* saved = std::get_if<changed_message>(&*change);
        if (!saved)
            return post_result{400};
        post_result result{200, post.edit_id};
        if (result.notification.serialize("message_updated", make_message_payload(saved->message)) || result.notification.json.size() > 65536)
            return post_result{400};
        auto audience = read_conversation_audience(db, post.conversation, 0, result.id, result.notification.quote.id);
        if (!audience)
            return std::unexpected(audience.error());
        result.audience = std::move(*audience);
        if (auto error = transaction->commit(); error)
            return std::unexpected(error);
        return result;
    }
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
