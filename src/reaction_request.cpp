#include <algorithm>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>

#include <chat/reaction.hpp>
#include <simdjson.h>
#include <sqlite3.h>

#include "chat_session.hpp"
#include <chat/error.hpp>
#include "database.hpp"
#include "message_changes.hpp"
#include "json_codec.hpp"

namespace
{
struct reaction_params
{
    std::int64_t conversation = 0;
    std::int64_t message = 0;
    std::optional<std::string> emoji;
};
}

boost::capy::task<simdjson::error_code> chat_session::handle_message_reaction(json_rpc_request& request, std::string& response)
{
    reaction_params params;
    if (!request.params.read(params) || params.conversation <= 0 || params.message <= 0 || !params.emoji ||
        (!params.emoji->empty() && std::ranges::find(chat::kReactionChoices, *params.emoji) == chat::kReactionChoices.end()))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    struct reaction_result
    {
        std::string acknowledgement, notification;
    };
    using outcome = std::variant<reaction_result, message_change_rejection>;
    auto reaction = co_await run_db(
        [&, user = *user_id_](sqlite_database& db) -> std::expected<outcome, sqlite_error>
        {
            auto tx = sqlite_transaction::begin_immediate(db);
            if (!tx)
            {
                return std::unexpected(std::move(tx.error()));
            }
            auto changed = set_message_reaction(db, user, params.conversation, params.message, *params.emoji);
            if (!changed)
            {
                return std::unexpected(std::move(changed.error()));
            }
            if (auto const* rejected = std::get_if<message_change_rejection>(&*changed))
            {
                return *rejected;
            }
            auto& change = std::get<changed_reaction>(*changed);
            reaction_result result;
            std::string payload;
            if (json_codec::to_string(change.update).get(payload) || serialize_json_rpc_success(payload, request.id, result.acknowledgement))
            {
                return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize reaction result"});
            }
            if (change.changed)
            {
                if (json_rpc_notification("reaction", change.update).get(result.notification))
                {
                    return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize reaction notification"});
                }
            }
            if (auto error = tx->commit(); error)
            {
                return std::unexpected(std::move(error));
            }
            return result;
        });
    if (!reaction)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<message_change_rejection>(&*reaction))
    {
        if (*rejected == message_change_rejection::kMuted)
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kGroupSpeechMuted, "Group speech is muted", std::move(request.id), response);
        }
        bool const unavailable = *rejected == message_change_rejection::kUnavailable;
        co_return serialize_json_rpc_error(unavailable ? chat::rpc_error::kMessageUnavailable : chat::rpc_error::kConversationUnavailable,
                                           unavailable ? "Message unavailable" : "Communication not allowed",
                                           std::move(request.id),
                                           response);
    }
    auto& result = std::get<reaction_result>(*reaction);
    if (!result.notification.empty())
    {
        co_await publish_conversation(params.conversation, std::move(result.notification), false, params.message);
    }
    response = std::move(result.acknowledgement);
    co_return simdjson::SUCCESS;
}
