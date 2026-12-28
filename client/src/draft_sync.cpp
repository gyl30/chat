#include "draft_sync.hpp"

#include <algorithm>
#include <chrono>
#include <string>
#include <string_view>
#include <utility>

#include "rpc_payload.hpp"

namespace chat::detail
{
namespace
{

constexpr std::size_t kMaxSyncedDraftBytes = 60 * 1024;

std::int64_t now_milliseconds()
{
    return std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
}

bool blank(conversation_draft const& value) { return value.text.empty() && !value.reply_to && !value.markdown && !value.mention_all; }

struct draft_list
{
    std::vector<conversation_draft> drafts;
};

}

void draft_sync::set_local_user(std::int64_t user)
{
    local_user_ = user;
    in_flight_.clear();
}

bool draft_sync::ready() const { return local_user_ > 0 && host_.remote_user() == local_user_ && host_.can_send(); }

void draft_sync::save(std::int64_t user, compose_draft value, result_handler<void> done)
{
    if (user <= 0 || user != local_user_ || value.conversation <= 0 || value.revision <= 0 || value.reply < 0)
    {
        done(std::unexpected(local_storage_error("无法保存草稿")));
        return;
    }
    if (journal().exec(R"SQL(
            INSERT INTO compose_drafts(user,conversation,revision,reply,body,updated,markdown,mention_all,edited,synced)
            VALUES(?,?,?,?,?,unixepoch(),?,?,?,0)
            ON CONFLICT(user,conversation) DO UPDATE SET revision=excluded.revision,reply=excluded.reply,body=excluded.body,
              updated=excluded.updated,markdown=excluded.markdown,mention_all=excluded.mention_all,edited=excluded.edited,synced=0
          )SQL",
                       user,
                       value.conversation,
                       value.revision,
                       value.reply,
                       std::string_view(value.text),
                       int(value.options.markdown),
                       int(value.options.mention_all),
                       now_milliseconds()))
    {
        done(std::unexpected(local_storage_error("无法保存草稿，请检查本地存储")));
        return;
    }
    done({});
    push();
}

void draft_sync::load(std::int64_t user, result_handler<std::vector<compose_draft>> done)
{
    if (user <= 0 || user != local_user_)
    {
        done(std::unexpected(local_storage_error("无法读取草稿")));
        return;
    }
    auto drafts = query_rows(
        journal(),
        "SELECT conversation,revision,reply,body,markdown,mention_all FROM compose_drafts "
        "WHERE user=? AND (body<>'' OR reply<>0 OR markdown<>0 OR mention_all<>0)",
        [](sqlite_statement const& row)
        {
            return compose_draft{row.column_int64(0),
                                 row.column_int64(1),
                                 row.column_int64(2),
                                 std::string(row.column_text(3)),
                                 {row.column_int64(4) != 0, row.column_int64(5) != 0}};
        },
        user);
    done(std::move(drafts).transform_error([](auto const&) { return local_storage_error("无法读取草稿"); }));
}

sqlite_error draft_sync::clear_sent(std::int64_t conversation, std::int64_t revision)
{
    return journal().exec(
        "UPDATE compose_drafts SET body='',reply=0,markdown=0,mention_all=0,edited=?,synced=0 WHERE user=? AND conversation=? AND revision=?",
        now_milliseconds(),
        local_user_,
        conversation,
        revision);
}

std::optional<draft_sync::local_draft> draft_sync::read_local(std::int64_t conversation)
{
    auto row = query_row(
        journal(),
        "SELECT body,reply,markdown,mention_all,edited,synced FROM compose_drafts WHERE user=? AND conversation=?",
        [conversation](sqlite_statement const& value)
        {
            return local_draft{{.conversation = conversation,
                                .text = std::string(value.column_text(0)),
                                .reply_to = value.column_int64(1),
                                .markdown = value.column_int64(2) != 0,
                                .mention_all = value.column_int64(3) != 0,
                                .edited = value.column_int64(4)},
                               value.column_int64(5) != 0};
        },
        local_user_,
        conversation);
    return row ? std::move(*row) : std::nullopt;
}

void draft_sync::store(conversation_draft const& value, bool synced)
{
    if (journal().exec(R"SQL(
            INSERT INTO compose_drafts(user,conversation,revision,reply,body,updated,markdown,mention_all,edited,synced)
            VALUES(?,?,?,?,?,unixepoch(),?,?,?,?)
            ON CONFLICT(user,conversation) DO UPDATE SET revision=excluded.revision,reply=excluded.reply,body=excluded.body,
              updated=excluded.updated,markdown=excluded.markdown,mention_all=excluded.mention_all,edited=excluded.edited,synced=excluded.synced
          )SQL",
                       local_user_,
                       value.conversation,
                       client::new_client_id(),
                       value.reply_to,
                       std::string_view(value.text),
                       int(value.markdown),
                       int(value.mention_all),
                       value.edited,
                       int(synced)))
    {
        host_.report_error(local_storage_error("无法保存同步的草稿"));
    }
}

void draft_sync::publish(conversation_draft const& value)
{
    auto revision = query_row(
        journal(),
        "SELECT revision FROM compose_drafts WHERE user=? AND conversation=?",
        [](sqlite_statement const& row) { return row.column_int64(0); },
        local_user_,
        value.conversation);
    host_.publish_draft({value.conversation,
                         revision && *revision ? **revision : client::new_client_id(),
                         value.reply_to,
                         value.text,
                         {value.markdown, value.mention_all}});
}

void draft_sync::apply(conversation_draft const& remote)
{
    if (local_user_ <= 0 || remote.conversation <= 0 || remote.edited <= 0)
    {
        return;
    }
    auto const local = read_local(remote.conversation);
    if (!local)
    {
        if (!blank(remote))
        {
            store(remote, true);
            publish(remote);
        }
        return;
    }
    if (remote.edited > local->value.edited)
    {
        store(remote, true);
        publish(remote);
    }
    else if (remote.edited == local->value.edited)
    {
        journal().exec(
            "UPDATE compose_drafts SET synced=1 WHERE user=? AND conversation=? AND edited=?", local_user_, remote.conversation, remote.edited);
    }
    else if (local->synced)
    {
        journal().exec("UPDATE compose_drafts SET synced=0 WHERE user=? AND conversation=?", local_user_, remote.conversation);
    }
}

void draft_sync::synchronize()
{
    if (!ready())
    {
        return;
    }
    host_.send_request("get_drafts",
                       {},
                       [this, user = local_user_](auto response)
                       {
                           if (!response || user != local_user_)
                           {
                               return;
                           }
                           draft_list list;
                           if (!read_payload(*response, list))
                           {
                               return;
                           }
                           for (auto const& remote : list.drafts)
                           {
                               apply(remote);
                           }
                           push();
                       });
}

void draft_sync::push()
{
    if (!ready())
    {
        return;
    }
    auto pending = query_rows(
        journal(),
        "SELECT conversation,body,reply,markdown,mention_all,edited FROM compose_drafts WHERE user=? AND synced=0 AND edited>0",
        [](sqlite_statement const& row)
        {
            return conversation_draft{.conversation = row.column_int64(0),
                                      .text = std::string(row.column_text(1)),
                                      .reply_to = row.column_int64(2),
                                      .markdown = row.column_int64(3) != 0,
                                      .mention_all = row.column_int64(4) != 0,
                                      .edited = row.column_int64(5)};
        },
        local_user_);
    if (!pending)
    {
        return;
    }
    for (auto& draft : *pending)
    {
        if (draft.text.size() > kMaxSyncedDraftBytes || !in_flight_.insert(draft.conversation).second)
        {
            continue;
        }
        auto params = make_params("conversation", draft.conversation, "text", draft.text, "edited", draft.edited);
        if (draft.reply_to)
        {
            params.add("reply_to", draft.reply_to);
        }
        if (draft.markdown)
        {
            params.add("markdown", true);
        }
        if (draft.mention_all)
        {
            params.add("mention_all", true);
        }
        host_.send_request("set_draft",
                           std::move(params),
                           [this, user = local_user_, sent = std::move(draft)](auto response)
                           {
                               in_flight_.erase(sent.conversation);
                               if (user != local_user_)
                               {
                                   return;
                               }
                               if (response)
                               {
                                   conversation_draft stored;
                                   if (read_payload(*response, stored))
                                   {
                                       apply(stored);
                                   }
                               }
                               else if (response.error().kind == error_kind::kRpc)
                               {
                                   journal().exec(blank(sent) ? "DELETE FROM compose_drafts WHERE user=? AND conversation=? AND edited=?"
                                                              : "UPDATE compose_drafts SET synced=1 WHERE user=? AND conversation=? AND edited=?",
                                                  user,
                                                  sent.conversation,
                                                  sent.edited);
                               }
                               if (response || response.error().kind == error_kind::kRpc)
                               {
                                   push();
                               }
                           });
    }
}
}
