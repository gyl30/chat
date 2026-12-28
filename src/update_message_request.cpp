#include <string>
#include <string_view>
#include <utility>

#include <simdjson.h>

#include "chat_session.hpp"
#include <chat/error.hpp>
#include "message_payload.hpp"
#include "message_changes.hpp"
#include "send_refusal.hpp"
#include "database.hpp"
#include "diagnostic_log.hpp"
#include <sqlite3.h>

simdjson::error_code chat_session::message_change_failure(message_change_rejection rejection, json_rpc_request& request, std::string& response)
{
    switch (rejection)
    {
        case message_change_rejection::kMuted:
            return serialize_json_rpc_error(chat::rpc_error::kGroupSpeechMuted, "Group speech is muted", std::move(request.id), response);
        case message_change_rejection::kUnavailable:
            return serialize_json_rpc_error(chat::rpc_error::kMessageUnavailable, "Message unavailable", std::move(request.id), response);
        case message_change_rejection::kAccountDeleted:
            return serialize_json_rpc_error(kAccountDeletedRefusal.code, kAccountDeletedRefusal.message, std::move(request.id), response);
        case message_change_rejection::kCannotSend:
            break;
    }
    return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Communication not allowed", std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_update_message(json_rpc_request& request, std::string& response)
{
    struct update_params
    {
        std::int64_t conversation = 0;
        std::int64_t message = 0;
        std::optional<std::string> text;
    };
    update_params params;
    auto const deleting = request.method == "delete_message";
    if (!request.params.read(params) || params.conversation <= 0 || params.message <= 0 ||
        (deleting ? params.text.has_value() : (!params.text || params.text->empty() || params.text->find('\0') != std::string::npos)))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    struct update_result
    {
        std::string acknowledgement;
        message_broadcast notification;
        bool cleared_pin;
    };
    using outcome = std::variant<update_result, message_change_rejection>;
    auto const user = *user_id_;
    auto update = co_await run_db(
        [&](sqlite_database& db) -> std::expected<outcome, sqlite_error>
        {
            auto tx = sqlite_transaction::begin_immediate(db);
            if (!tx)
            {
                return std::unexpected(std::move(tx.error()));
            }
            std::optional<std::string_view> text;
            if (params.text)
            {
                text = *params.text;
            }
            auto changed = change_message_body(db, user, params.conversation, params.message, text);
            if (!changed)
            {
                return std::unexpected(std::move(changed.error()));
            }
            if (auto const* rejection = std::get_if<message_change_rejection>(&*changed))
            {
                return *rejection;
            }
            auto const& saved = std::get<changed_message>(*changed);
            update_result result{{}, {}, saved.cleared_pin};
            auto value = make_message_payload(saved.message);
            if (serialize_json_rpc_value(value, request.id, result.acknowledgement))
            {
                return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize updated message"});
            }
            if (saved.changed)
            {
                if (result.notification.serialize("message_updated", std::move(value)))
                {
                    return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize updated message notification"});
                }
                if (result.notification.json.size() > 64 * 1024)
                {
                    return std::unexpected(sqlite_error{SQLITE_TOOBIG, "updated message exceeds the frame limit"});
                }
            }
            if (auto error = tx->commit(); error)
            {
                return std::unexpected(std::move(error));
            }
            chat::diagnostics::log(
                "layer=server event=message_update_commit connection={} user={} conversation={} message_id={} edited_at={} deleted={} changed={}",
                connection_id_,
                user,
                params.conversation,
                params.message,
                saved.message.edited_at.value_or(0),
                deleting,
                saved.changed);
            return result;
        });
    if (!update)
    {
        chat::diagnostics::log("layer=server event=message_update_failed connection={} user={} conversation={} message_id={} code={}",
                               connection_id_,
                               user,
                               params.conversation,
                               params.message,
                               update.error().code);
        co_return update.error().code == SQLITE_TOOBIG ? serialize_json_rpc_invalid_params(std::move(request.id), response)
                                                       : serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<message_change_rejection>(&*update))
    {
        chat::diagnostics::log("layer=server event=message_update_rejected connection={} user={} conversation={} message_id={} rejection={}",
                               connection_id_,
                               user,
                               params.conversation,
                               params.message,
                               static_cast<int>(*rejected));
        co_return message_change_failure(*rejected, request, response);
    }
    auto& result = std::get<update_result>(*update);
    if (!result.notification.json.empty())
    {
        co_await publish_conversation(
            params.conversation, std::move(result.notification.json), false, result.notification.id, &result.notification.quote);
    }
    if (result.cleared_pin)
    {
        co_await publish_conversation_changed(params.conversation);
    }
    response = std::move(result.acknowledgement);
    co_return simdjson::SUCCESS;
}
