#include "text_outbox.hpp"

#include <algorithm>
#include <chrono>
#include <limits>
#include <string_view>

#include "diagnostic_log.hpp"

namespace chat::detail
{
namespace
{
request_params text_params(pending_text const& item)
{
    request_params params = make_params("conversation", item.conversation, "text", item.text, "client_id", item.client_id);
    if (item.options.mention_all)
    {
        params.add("mention_all", true);
    }
    if (item.options.markdown)
    {
        params.add("markdown", true);
    }
    if (item.reply_to > 0)
    {
        params.add("reply_to", item.reply_to);
    }
    return params;
}
}

std::expected<std::vector<pending_text>, error> text_outbox::read_pending()
{
    return read_rows(journal().prepare(
        "SELECT client,conversation,COALESCE(reply,0),created,body,rejection,markdown,mention_all FROM text_outbox WHERE user=? ORDER BY rowid",
        local_user_));
}

std::expected<std::vector<pending_text>, error> text_outbox::read_ready()
{
    std::string blocked = "[";
    auto append_conversations = [&blocked](auto const& pending)
    {
        for (auto const& entry : pending)
        {
            if (blocked.size() > 1)
            {
                blocked += ',';
            }
            blocked += std::to_string(entry.first);
        }
    };
    append_conversations(sending_);
    append_conversations(deferred_);
    blocked += ']';
    return read_rows(journal().prepare(R"SQL(
        SELECT client,conversation,COALESCE(reply,0),created,body,rejection,markdown,mention_all
        FROM text_outbox
        WHERE rowid IN (
            SELECT min(rowid) FROM text_outbox
            WHERE user=?1 AND rejection=0 AND conversation NOT IN (SELECT value FROM json_each(?2))
            GROUP BY conversation
        )
        ORDER BY rowid
    )SQL",
                                       local_user_,
                                       std::string_view(blocked)));
}

std::expected<std::vector<pending_text>, error> text_outbox::read_rows(std::expected<sqlite_statement, sqlite_error> query)
{
    if (!query)
    {
        return std::unexpected(local_storage_error("无法读取本地待发送消息"));
    }
    std::vector<pending_text> items;
    for (;;)
    {
        auto row = query->step();
        if (!row)
        {
            return std::unexpected(local_storage_error("无法读取本地待发送消息"));
        }
        if (!*row)
        {
            return items;
        }
        auto const id = query->column_int64(0);
        auto const conversation = query->column_int64(1);
        auto const active = sending_.find(conversation);
        bool const sending = active != sending_.end() && active->second == id;
        auto const rejection = static_cast<int>(query->column_int64(5));
        auto state = sending ? outbox_state::kSending : outbox_state::kQueued;
        if (rejection != 0)
        {
            state = outbox_state::kFailed;
        }
        items.push_back({
            .client_id = id,
            .conversation = conversation,
            .reply_to = query->column_int64(2),
            .created = query->column_int64(3),
            .text = std::string(query->column_text(4)),
            .state = state,
            .rejection = rejection,
            .options = {query->column_int64(6) != 0, query->column_int64(7) != 0},
        });
    }
}

void text_outbox::flush()
{
    if (host_.remote_user() == 0 || host_.remote_user() != local_user_ || !journal().is_open() || !host_.can_send())
    {
        return;
    }
    auto items = read_ready();
    if (!items)
    {
        host_.report_error(items.error());
        return;
    }
    for (auto& item : *items)
    {
        if (!deferred_.contains(item.conversation) && sending_.try_emplace(item.conversation, item.client_id).second)
        {
            send(std::move(item));
        }
    }
}

void text_outbox::send(pending_text item)
{
    item.state = outbox_state::kSending;
    host_.publish_outbox(item);
    diagnostics::log("layer=sdk event=outbox_attempt connection={} user={} conversation={} client_id={}",
                     host_.connection_serial(),
                     host_.remote_user(),
                     item.conversation,
                     item.client_id);
    auto params = text_params(item);
    host_.send_request("send_message",
                       std::move(params),
                       [this, user = host_.remote_user(), item = std::move(item)](auto response) mutable
                       {
                           sending_.erase(item.conversation);
                           if (response)
                           {
                               auto value = read_receipt(*response);
                               if (!journal().exec("DELETE FROM text_outbox WHERE user=? AND client=?", user, item.client_id))
                               {
                                   diagnostics::log("layer=sdk event=outbox_removed user={} conversation={} client_id={} message_id={}",
                                                    user,
                                                    item.conversation,
                                                    item.client_id,
                                                    value.id);
                                   host_.deliver_message(std::move(value));
                                   flush();
                                   return;
                               }
                               diagnostics::log("layer=sdk event=outbox_removal_failed user={} conversation={} client_id={} message_id={}",
                                                user,
                                                item.conversation,
                                                item.client_id,
                                                value.id);
                               host_.report_error(local_storage_error("服务器已确认消息，但无法清理本地待发送记录"));
                           }
                           else if (response.error().kind == error_kind::kRpc)
                           {
                               auto const code = response.error().code;
                               if (!journal().exec(R"SQL(UPDATE text_outbox SET rejection=?1,
                                       reply=CASE WHEN ?1=?5 THEN NULL ELSE reply END
                                       WHERE user=?2 AND conversation=?3
                                       AND (client=?4 OR (?1 IN (?5,?6) AND rejection=0)))SQL",
                                                   code,
                                                   user,
                                                   item.conversation,
                                                   item.client_id,
                                                   std::to_underlying(rpc_error::kConversationUnavailable),
                                                   std::to_underlying(rpc_error::kGroupSpeechMuted)))
                               {
                                   diagnostics::log("layer=sdk event=outbox_rejected user={} conversation={} client_id={} code={}",
                                                    user,
                                                    item.conversation,
                                                    item.client_id,
                                                    code);
                                   if (auto rows = read_pending())
                                   {
                                       for (auto& row : *rows)
                                       {
                                           if (row.conversation == item.conversation && row.rejection == code)
                                           {
                                               host_.publish_outbox(std::move(row));
                                           }
                                       }
                                   }
                                   flush();
                                   return;
                               }
                               host_.report_error(local_storage_error("无法保存消息的拒绝状态"));
                           }
                           else if (response.error().kind != error_kind::kTransport)
                           {
                               host_.report_error(response.error());
                           }
                           diagnostics::log(
                               "layer=sdk event=outbox_unknown user={} conversation={} client_id={}", user, item.conversation, item.client_id);
                           deferred_.emplace(item.conversation, item.client_id);
                           publish_current(item.client_id);
                           flush();
                       });
}

void text_outbox::publish_current(std::int64_t client_id)
{
    auto rows = read_pending();
    if (!rows)
    {
        host_.report_error(rows.error());
        return;
    }
    if (auto row = std::ranges::find(*rows, client_id, &pending_text::client_id); row != rows->end())
    {
        host_.publish_outbox(std::move(*row));
    }
}

void text_outbox::save_draft(std::int64_t user, compose_draft value, result_handler<void> done)
{
    if (user <= 0 || user != local_user_ || value.conversation <= 0 || value.revision <= 0 || value.reply < 0)
    {
        done(std::unexpected(local_storage_error("无法保存草稿")));
        return;
    }
    auto const error = value.text.empty() && !value.reply && !value.options.markdown && !value.options.mention_all
                           ? journal().exec("DELETE FROM compose_drafts WHERE user=? AND conversation=?", user, value.conversation)
                           : journal().exec(R"SQL(
            INSERT INTO compose_drafts(user,conversation,revision,reply,body,updated,markdown,mention_all)
            VALUES(?,?,?,?,?,unixepoch(),?,?)
            ON CONFLICT(user,conversation) DO UPDATE SET revision=excluded.revision,reply=excluded.reply,
              body=excluded.body,updated=excluded.updated,markdown=excluded.markdown,mention_all=excluded.mention_all
          )SQL",
                                            user,
                                            value.conversation,
                                            value.revision,
                                            value.reply,
                                            std::string_view(value.text),
                                            int(value.options.markdown),
                                            int(value.options.mention_all));
    done(error ? std::unexpected(local_storage_error("无法保存草稿，请检查本地存储")) : std::expected<void, chat::error>{});
}

void text_outbox::load_drafts(std::int64_t user, result_handler<std::vector<compose_draft>> done)
{
    if (user <= 0 || user != local_user_)
    {
        done(std::unexpected(local_storage_error("无法读取草稿")));
        return;
    }
    auto query = journal().prepare("SELECT conversation,revision,reply,body,markdown,mention_all FROM compose_drafts WHERE user=?", user);
    if (!query)
    {
        done(std::unexpected(local_storage_error("无法读取草稿")));
        return;
    }
    std::vector<compose_draft> drafts;
    for (;;)
    {
        auto row = query->step();
        if (!row)
        {
            done(std::unexpected(local_storage_error("无法读取草稿")));
            return;
        }
        if (!*row)
        {
            done(std::move(drafts));
            return;
        }
        drafts.push_back({query->column_int64(0),
                          query->column_int64(1),
                          query->column_int64(2),
                          std::string(query->column_text(3)),
                          {query->column_int64(4) != 0, query->column_int64(5) != 0}});
    }
}

void text_outbox::queue(pending_text item, std::int64_t draft_revision, result_handler<void> handler)
{
    if (local_user_ == 0)
    {
        handler(std::unexpected(make_error(error_kind::kTransport, "Not authenticated")));
        return;
    }
    if (item.conversation <= 0 || item.client_id <= 0 || item.reply_to < 0 || item.text.empty() || item.text.contains('\0'))
    {
        handler(std::unexpected(make_error(error_kind::kRpc, "Invalid params", std::to_underlying(rpc_error::kInvalidParams))));
        return;
    }
    auto payload = encode_request("send_message", text_params(item), std::numeric_limits<std::int64_t>::max());
    if (!payload)
    {
        handler(std::unexpected(payload.error()));
        return;
    }
    item.created = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
    auto transaction = sqlite_transaction::begin_immediate(journal());
    if (!transaction ||
        journal().exec("INSERT INTO text_outbox(user,client,conversation,body,reply,created,markdown,mention_all) VALUES(?,?,?,?,NULLIF(?,0),?,?,?)",
                       local_user_,
                       item.client_id,
                       item.conversation,
                       item.text,
                       item.reply_to,
                       item.created,
                       int(item.options.markdown),
                       int(item.options.mention_all)) ||
        (draft_revision &&
         journal().exec(
             "DELETE FROM compose_drafts WHERE user=? AND conversation=? AND revision=?", local_user_, item.conversation, draft_revision)) ||
        transaction->commit())
    {
        handler(std::unexpected(local_storage_error("无法保存待发送消息，请检查本地存储")));
        return;
    }

    diagnostics::log("layer=sdk event=outbox_commit user={} conversation={} client_id={} bytes={}",
                     local_user_,
                     item.conversation,
                     item.client_id,
                     item.text.size());
    handler({});
    host_.publish_outbox(std::move(item));
    flush();
}

void text_outbox::list(result_handler<std::vector<pending_text>> handler)
{
    if (local_user_ == 0)
    {
        handler(std::unexpected(local_storage_error("无法读取本地待发送消息")));
        return;
    }
    auto items = read_pending();
    if (!items || !host_.remote_user() || std::ranges::none_of(*items, [](auto const& item) { return item.rejection == std::to_underlying(rpc_error::kGroupSpeechMuted); }))
    {
        handler(std::move(items));
        return;
    }
    host_.search_scopes(result_handler<std::vector<message_search_scope>>{
        [this, user = local_user_, items = std::move(*items), handler = std::move(handler)](auto scopes) mutable
        {
            if (scopes && user == local_user_)
            {
                for (auto const& item : items)
                {
                    if (item.rejection == std::to_underlying(rpc_error::kGroupSpeechMuted) &&
                        std::ranges::find(*scopes, item.conversation, &message_search_scope::id) == scopes->end())
                    {
                        if (auto e = journal().exec("UPDATE text_outbox SET rejection=?1,reply=NULL WHERE user=?2 AND client=?3 AND rejection=?4",
                                                    std::to_underlying(rpc_error::kConversationUnavailable),
                                                    user,
                                                    item.client_id,
                                                    std::to_underlying(rpc_error::kGroupSpeechMuted));
                            e)
                        {
                            handler(std::unexpected(local_storage_error("无法更新不可用会话的待发送消息")));
                            return;
                        }
                    }
                }
                handler(read_pending());
            }
            else
            {
                handler(std::move(items));
            }
        }});
}

void text_outbox::change(std::int64_t id, bool discard, result_handler<void> handler)
{
    if (local_user_ == 0 || (!discard && host_.remote_user() == 0) ||
        std::ranges::any_of(sending_, [id](auto const& active) { return active.second == id; }))
    {
        handler(std::unexpected(local_storage_error("当前无法操作这条待发送消息")));
        return;
    }
    if (journal().exec(discard ? "DELETE FROM text_outbox WHERE user=? AND client=?"
                               : "UPDATE text_outbox SET rejection=0 WHERE user=? AND client=? AND rejection<>0",
                       local_user_,
                       id) ||
        journal().changes() == 0)
    {
        handler(std::unexpected(local_storage_error("无法更新本地待发送消息")));
        return;
    }
    if (discard)
    {
        std::erase_if(deferred_, [id](auto const& head) { return head.second == id; });
    }
    handler({});
    flush();
}

void text_outbox::conversation_unavailable(std::int64_t conversation)
{
    if (!local_user_ || !journal().is_open())
    {
        return;
    }
    if (auto e = journal().exec(
            "UPDATE text_outbox SET rejection=?,reply=NULL WHERE user=? AND conversation=?", std::to_underlying(rpc_error::kConversationUnavailable), local_user_, conversation);
        e)
    {
        host_.report_error(local_storage_error("无法更新不可用会话的待发送消息"));
    }
    if (auto items = read_pending())
    {
        for (auto& item : *items)
        {
            if (item.conversation == conversation)
            {
                host_.publish_outbox(std::move(item));
            }
        }
    }
}
}
