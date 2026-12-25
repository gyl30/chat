#include <string>
#include <utility>
#include <vector>

#include <simdjson.h>
#include <chat/conversation.hpp>
#include <chat/error.hpp>

#include "chat_session.hpp"
#include "draft_store.hpp"
#include "timestamp.hpp"
#include "json_codec.hpp"

namespace
{

struct draft_list
{
    std::vector<chat::conversation_draft> drafts;
};

}

boost::capy::task<simdjson::error_code> chat_session::handle_drafts(json_rpc_request& request, std::string& response)
{
    if (request.method == "get_drafts")
    {
        auto drafts = co_await read_db([user = *user_id_](sqlite_database& db) { return read_drafts(db, user); });
        if (!drafts)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        co_return serialize_json_rpc_value(draft_list{std::move(*drafts)}, std::move(request.id), response);
    }

    chat::conversation_draft draft;
    if (!request.params.read(draft) || draft.conversation <= 0 || draft.reply_to < 0 || draft.edited <= 0 || draft.text.contains('\0'))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto saved = co_await run_db([&, user = *user_id_](sqlite_database& db) { return save_draft(db, user, draft, epoch_milliseconds()); });
    if (!saved)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*saved)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response);
    }
    if ((*saved)->changed)
    {
        if (std::string json; !json_rpc_notification("draft_changed", (*saved)->draft).get(json))
        {
            publish_to_user(*user_id_, json);
        }
    }
    co_return serialize_json_rpc_value((*saved)->draft, std::move(request.id), response);
}
