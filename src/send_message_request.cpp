#include <cstdint>
#include <algorithm>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

#include <simdjson.h>
#include <spdlog/spdlog.h>

#include "chat_session.hpp"
#include <chat/error.hpp>
#include "message_payload.hpp"
#include "s3_objects.hpp"
#include "upload_store.hpp"
#include "database.hpp"
#include "diagnostic_log.hpp"
#include "message_history.hpp"
#include "message_store.hpp"
#include "send_refusal.hpp"
#include "json_codec.hpp"
#include <chat/text.hpp>
#include <set>
#include <sqlite3.h>

namespace
{

constexpr std::size_t kMaxMessageSize = 64 * 1024;

struct send_message_params
{
    static constexpr std::string_view kDefaultedFields[] = {"markdown", "mention_all"};
    std::int64_t conversation = 0;
    std::optional<std::string> text;
    std::optional<std::int64_t> reply_to;
    std::optional<std::int64_t> forward;
    std::optional<std::vector<std::int64_t>> bundle;
    std::optional<std::vector<std::string>> poll_options;
    std::optional<chat::poll_settings> poll_settings;
    bool markdown = false;
    bool mention_all = false;
    std::optional<std::int64_t> upload;
    std::optional<std::int64_t> client_id;
    std::optional<std::string> caption;
};

bool read_send_params(json_rpc_params& params, send_message_params& value, bool attaching)
{
    if (attaching)
    {
        struct finish_params
        {
            std::int64_t upload = 0;
            std::optional<std::int64_t> reply_to;
            std::optional<std::string> caption;
        };
        finish_params finish;
        if (!params.read(finish) || finish.upload <= 0 || (finish.reply_to && *finish.reply_to <= 0) ||
            (finish.caption && !chat::valid_caption(*finish.caption)))
        {
            return false;
        }
        value.upload = finish.upload;
        value.reply_to = finish.reply_to;
        value.caption = std::move(finish.caption);
        return true;
    }
    if (!params.read(value) || value.upload || value.caption || value.conversation <= 0 || !value.client_id || *value.client_id <= 0 ||
        (value.reply_to && *value.reply_to <= 0))
    {
        return false;
    }
    if (value.poll_settings && !value.poll_options)
    {
        return false;
    }
    if (value.poll_options)
    {
        if (!value.text || !chat::valid_short_text(*value.text, chat::kMaxPollQuestionLength) || value.bundle || value.forward || value.markdown ||
            value.mention_all || value.reply_to)
        {
            return false;
        }
        auto const& options = *value.poll_options;
        if (options.size() < chat::kMinPollOptions || options.size() > chat::kMaxPollOptions)
        {
            return false;
        }
        if (value.poll_settings)
        {
            auto const& settings = *value.poll_settings;
            if (settings.correct < 0 || settings.correct > static_cast<std::int64_t>(options.size()) || (settings.correct && settings.multiple) ||
                (!settings.explanation.empty() &&
                 (!settings.correct || !chat::valid_short_text(settings.explanation, chat::kMaxPollExplanationLength))))
            {
                return false;
            }
        }
        std::set<std::string_view> unique;
        return std::ranges::all_of(
            options, [&](auto const& label) { return chat::valid_short_text(label, chat::kMaxPollOptionLength) && unique.insert(label).second; });
    }
    if (value.bundle)
    {
        auto& ids = *value.bundle;
        if (ids.size() < 2 || ids.size() > 50 || value.text || value.forward || value.reply_to || value.markdown || value.mention_all)
        {
            return false;
        }
        std::ranges::sort(ids);
        if (ids.front() <= 0 || std::ranges::adjacent_find(ids) != ids.end())
        {
            return false;
        }
        value.text = "聊天记录";
        return true;
    }
    if (value.forward)
    {
        return *value.forward > 0 && !value.text && !value.reply_to && !value.markdown && !value.mention_all;
    }
    return value.text && !value.text->empty() && !value.text->contains('\0');
}

struct delivery
{
    std::string acknowledgement;
    message_broadcast notification;
};

struct hidden_receipt
{
    std::int64_t id, conversation, from, client_id;
    bool hidden = true;
};

using send_outcome = std::variant<delivery, message_write_rejection>;

std::optional<send_refusal> write_refusal(message_write_rejection rejection)
{
    switch (rejection)
    {
        case message_write_rejection::kMuted:
            return send_access_refusal(send_access::kMuted);
        case message_write_rejection::kPeerBlocked:
            return send_access_refusal(send_access::kPeerBlocked);
        case message_write_rejection::kBlockedByPeer:
            return send_access_refusal(send_access::kBlockedByPeer);
        case message_write_rejection::kAccountDeleted:
            return send_access_refusal(send_access::kAccountDeleted);
        case message_write_rejection::kUnavailable:
        case message_write_rejection::kInvalidClientId:
            break;
    }
    return std::nullopt;
}

std::expected<send_outcome, sqlite_error> format_delivery(sqlite_database& db,
                                                          message_to_write const& input,
                                                          message_write_outcome const& outcome,
                                                          json_rpc_id const& request_id)
{
    if (auto const* rejected = std::get_if<message_write_rejection>(&outcome))
    {
        return *rejected;
    }
    auto const& sent = std::get<message_write>(outcome);
    auto message = read_message(db, input.sender, input.conversation, sent.id);
    if (!message)
    {
        return std::unexpected(std::move(message.error()));
    }
    delivery result;
    if (!*message)
    {
        if (sent.inserted)
        {
            return message_write_rejection::kUnavailable;
        }
        hidden_receipt receipt{sent.id, input.conversation, input.sender, input.client_id};
        if (serialize_json_rpc_value(receipt, request_id, result.acknowledgement))
        {
            return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize stored receipt"});
        }
        return result;
    }
    auto value = make_message_payload(**message, true);
    if (serialize_json_rpc_value(value, request_id, result.acknowledgement))
    {
        return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize message acknowledgement"});
    }
    if (sent.inserted)
    {
        if (result.notification.serialize("message", std::move(value)))
        {
            return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize message notification"});
        }
        if (result.notification.json.size() > kMaxMessageSize)
        {
            return std::unexpected(sqlite_error{SQLITE_TOOBIG, "message exceeds the frame limit"});
        }
    }
    return result;
}

std::expected<send_outcome, sqlite_error> persist_delivery(
    sqlite_database& db, message_to_write const& message, json_rpc_id const& request_id, std::string_view key = {}, std::int64_t upload = 0)
{
    auto transaction = sqlite_transaction::begin_immediate(db);
    if (!transaction)
    {
        return std::unexpected(std::move(transaction.error()));
    }
    if (upload)
    {
        auto registered = register_uploaded_file(db, upload);
        if (!registered)
        {
            return std::unexpected(registered.error());
        }
        if (!*registered)
        {
            return message_write_rejection::kUnavailable;
        }
    }
    auto saved = insert_message(db, message, key);
    if (!saved)
    {
        return std::unexpected(std::move(saved.error()));
    }
    auto formatted = format_delivery(db, message, *saved, request_id);
    if (!formatted || std::holds_alternative<message_write_rejection>(*formatted))
    {
        return formatted;
    }
    if (auto error = transaction->commit(); error)
    {
        return std::unexpected(std::move(error));
    }
    auto const& stored = std::get<message_write>(*saved);
    chat::diagnostics::log("layer=server event={} user={} conversation={} client_id={} message_id={} upload={}",
                           stored.inserted ? "message_commit" : "message_deduplicated",
                           message.sender,
                           message.conversation,
                           message.client_id,
                           stored.id,
                           upload);
    return formatted;
}

std::expected<std::optional<send_outcome>, sqlite_error> check_attachment_delivery(sqlite_database& db,
                                                                                   message_to_write const& message,
                                                                                   json_rpc_id const& id)
{
    auto snapshot = sqlite_transaction::begin_read(db);
    if (!snapshot)
    {
        return std::unexpected(std::move(snapshot.error()));
    }
    auto checked = check_message_write(db, message, true);
    if (!checked)
    {
        return std::unexpected(std::move(checked.error()));
    }
    if (!*checked)
    {
        return std::nullopt;
    }
    return format_delivery(db, message, **checked, id);
}

}

boost::capy::task<simdjson::error_code> chat_session::handle_send_message(json_rpc_request& request, std::string& response)
{
    send_message_params params{};
    bool const attaching = request.method == "finish_attachment";
    if (!read_send_params(request.params, params, attaching))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto const user = *user_id_;
    std::expected<send_outcome, sqlite_error> delivered;
    if (attaching)
    {
        auto task = co_await read_db([&](sqlite_database& db) { return read_upload(db, user, device_, *params.upload); });
        if (!task)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!*task)
        {
            auto sent = co_await find_sent_message(*params.upload);
            if (!sent)
            {
                co_return serialize_json_rpc_server_error(std::move(request.id), response);
            }
            if (*sent && (**sent).member && ((**sent).attachment || (**sent).deleted))
            {
                co_return serialize_json_rpc_success((**sent).json, std::move(request.id), response);
            }
        }
        if (!*task || (**task).state != "active" || (**task).parts.empty() || (**task).parts.back().etag.empty())
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kUploadUnavailable, "Attachment upload incomplete", std::move(request.id), response);
        }
        auto const& t = **task;
        if (t.voice && params.caption)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        params.conversation = t.conversation;
        message_to_write message{user, t.conversation, t.client_id, t.filename, params.reply_to};
        message.caption = params.caption ? std::string_view(*params.caption) : std::string_view{};
        auto preflight = co_await read_db([&](sqlite_database& db) { return check_attachment_delivery(db, message, request.id); });
        if (!preflight)
        {
            delivered = std::unexpected(preflight.error());
        }
        else if (*preflight)
        {
            delivered = std::move(**preflight);
        }
        else
        {
            if (auto completed = co_await objects_.complete(t); !completed)
            {
                chat::diagnostics::log("layer=server event=object_complete upload={} result=failed http_status={} reason={}",
                                       t.id,
                                       completed.error().status,
                                       completed.error().reason);
                co_return serialize_json_rpc_error(chat::rpc_error::kServerError, "Multipart completion failed", std::move(request.id), response);
            }

            chat::diagnostics::log("layer=server event=object_complete upload={} result=ok", t.id);
            delivered = co_await run_db([&](sqlite_database& db) { return persist_delivery(db, message, request.id, t.key, t.id); });
        }
    }
    else
    {
        delivered = co_await run_db(
            [&](sqlite_database& db) -> std::expected<send_outcome, sqlite_error>
            {
                return persist_delivery(db,
                                        {user,
                                         params.conversation,
                                         *params.client_id,
                                         params.text.value_or(""),
                                         params.reply_to,
                                         params.forward,
                                         params.markdown,
                                         params.mention_all,
                                         params.bundle ? std::span<const std::int64_t>(*params.bundle) : std::span<const std::int64_t>{},
                                         params.poll_options ? std::span<const std::string>(*params.poll_options) : std::span<const std::string>{},
                                         params.poll_settings.value_or(chat::poll_settings{})},
                                        request.id);
            });
    }
    if (!delivered)
    {
        chat::diagnostics::log(
            "layer=server event=message_failed user={} conversation={} code={}", user, params.conversation, delivered.error().code);
        if (attaching)
        {
            spdlog::warn("attachment publication failed (SQLite {})", delivered.error().code);
        }
        co_return delivered.error().code == SQLITE_TOOBIG ? serialize_json_rpc_invalid_params(std::move(request.id), response)
                                                          : serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<message_write_rejection>(&*delivered))
    {
        chat::diagnostics::log(
            "layer=server event=message_rejected user={} conversation={} rejection={}", user, params.conversation, static_cast<int>(*rejected));
        if (auto const refusal = write_refusal(*rejected))
        {
            co_return serialize_json_rpc_error(refusal->code, refusal->message, std::move(request.id), response);
        }
        co_return *rejected == message_write_rejection::kUnavailable
            ? serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response)
            : serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto& result = std::get<delivery>(*delivered);
    if (!result.notification.json.empty())
    {
        co_await publish_conversation(
            params.conversation, std::move(result.notification.json), false, result.notification.id, &result.notification.quote);
    }
    response = std::move(result.acknowledgement);
    co_return simdjson::SUCCESS;
}

boost::capy::task<std::expected<std::optional<chat_session::sent_message>, sqlite_error>> chat_session::find_sent_message(std::int64_t client_id)
{
    co_return co_await read_db(
        [=, user = *user_id_](sqlite_database& db) -> std::expected<std::optional<sent_message>, sqlite_error>
        {
            auto snapshot = sqlite_transaction::begin_read(db);
            if (!snapshot)
            {
                return std::unexpected(std::move(snapshot.error()));
            }
            auto stored = find_client_message(db, user, client_id);
            if (!stored)
            {
                return std::unexpected(std::move(stored.error()));
            }
            if (!*stored)
            {
                return std::nullopt;
            }
            sent_message result{(*stored)->conversation, (*stored)->deleted, (*stored)->attachment, (*stored)->member, {}};
            auto current = read_message(db, user, result.conversation, (*stored)->id);
            if (!current)
            {
                return std::unexpected(std::move(current.error()));
            }
            if (*current)
            {
                auto value = make_message_payload(**current, true);
                if (json_codec::to_string(value).get(result.json))
                {
                    return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize stored message"});
                }
            }
            else if (result.member)
            {
                hidden_receipt receipt{(*stored)->id, result.conversation, user, client_id};
                if (json_codec::to_string(receipt).get(result.json))
                {
                    return std::unexpected(sqlite_error{SQLITE_ERROR, "cannot serialize stored receipt"});
                }
            }
            return result;
        });
}
