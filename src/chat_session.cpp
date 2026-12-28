#include <algorithm>
#include <atomic>
#include <charconv>
#include <cstdint>
#include <string>
#include <vector>

#include <spdlog/spdlog.h>
#include <utility>
#include <string_view>
#include <system_error>

#include <boost/capy/when_all.hpp>
#include <boost/corosio/timeout.hpp>

#include "chat_session.hpp"
#include "server_events.hpp"
#include "message_payload.hpp"
#include "invite_attempts.hpp"
#include "database.hpp"
#include "diagnostic_log.hpp"
#include "conversation_store.hpp"
#include "upload_store.hpp"
#include "user_store.hpp"
#include "timestamp.hpp"

namespace
{

constexpr std::size_t kMaxQueuedMessages = 64;
std::atomic_uint64_t next_connection_id{};

}

chat_session::chat_session(websocket_connection& connection,
                           online_users& users,
                           invite_attempts& invite_attempts,
                           blocking_worker& passwords,
                           database& storage,
                           s3_objects& objects,
                           std::chrono::steady_clock::time_point authentication_deadline)
    : connection_(connection),
      users_(users),
      invite_attempts_(invite_attempts),
      passwords_(passwords),
      database_(storage),
      objects_(objects),
      authentication_deadline_(authentication_deadline),
      connection_id_(++next_connection_id)
{
}

bool chat_session::enqueue_message(std::string message, std::int64_t conversation, std::int64_t message_id)
{
    if (login_id_ && !revoked_ && epoch_milliseconds() >= login_expires_)
    {
        invalidate_login();
    }
    if (revoked_)
    {
        return false;
    }
    if (outgoing_messages_.size() >= kMaxQueuedMessages)
    {
        connection_.close();
        return false;
    }

    outgoing_messages_.push_back({std::move(message), conversation, message_id});
    connection_.interrupt_receive();
    return true;
}

void chat_session::publish_to_user(std::int64_t user, std::string const& message)
{
    for (auto* session : users_.sessions(user))
    {
        session->enqueue_message(message);
    }
}

void chat_session::invalidate_login()
{
    revoked_ = true;
    outgoing_messages_.clear();
    connection_.interrupt_receive();
}

void chat_session::publish_login_changes(std::span<std::int64_t const> revoked)
{
    for (auto* connection : users_.sessions(*user_id_))
    {
        if (std::ranges::find(revoked, connection->login_id_) != revoked.end())
        {
            connection->revoked_in_flight_ = connection != this && connection->exchanging_request_;
            connection->invalidate_login();
        }
        else if (connection != this)
        {
            if (std::string json; !json_rpc_notification("login_sessions_changed", json_rpc_no_params{}).get(json))
            {
                connection->enqueue_message(std::move(json));
            }
        }
    }
}

boost::capy::task<void> chat_session::publish_presence(bool online)
{
    auto const user = *user_id_;
    auto watchers = co_await database_.read([=](sqlite_database& db) { return read_presence_watchers(db, user); });
    if (!watchers)
    {
        spdlog::warn("presence update failed (SQLite {})", watchers.error().code);
        co_return;
    }
    if (!online && !users_.sessions(user).empty())
    {
        co_return;
    }
    std::string notification;
    if (json_rpc_notification("presence", chat::presence{user, online}).get(notification))
    {
        co_return;
    }
    for (auto const watcher : *watchers)
    {
        publish_to_user(watcher, notification);
    }
}

boost::capy::task<chat_session::notification_result> chat_session::publish_conversation(
    std::int64_t conversation, std::string notification, bool require_sender_permission, std::int64_t message, quoted_notification const* quote)
{
    auto recipients = co_await database_.read(
        [=, user = *user_id_, login = login_id_](sqlite_database& db) -> std::expected<std::optional<conversation_audience>, sqlite_error>
        {
            auto snapshot = sqlite_transaction::begin_read(db);
            if (!snapshot)
            {
                return std::unexpected(std::move(snapshot.error()));
            }
            if (require_sender_permission)
            {
                auto active = login_active(db, login, epoch_milliseconds());
                if (!active)
                {
                    return std::unexpected(active.error());
                }
                if (!*active)
                {
                    return std::nullopt;
                }
                auto allowed = can_send_to_conversation(db, conversation, user);
                if (!allowed)
                {
                    return std::unexpected(std::move(allowed.error()));
                }
                if (*allowed != send_access::kAllowed)
                {
                    return std::nullopt;
                }
            }
            auto result = read_conversation_audience(db, conversation, require_sender_permission ? user : 0, message, quote ? quote->id : 0);
            if (!result)
            {
                return std::unexpected(std::move(result.error()));
            }
            if (auto error = snapshot->commit(); error)
            {
                return std::unexpected(std::move(error));
            }
            return std::move(*result);
        });
    if (!recipients)
    {
        spdlog::warn("conversation notification lookup failed (SQLite {})", recipients.error().code);
        co_return notification_result::kFailed;
    }
    if (!*recipients || (require_sender_permission && revoked_))
    {
        co_return notification_result::kDenied;
    }
    bool realtime = false;
    for (auto const& [recipient, omit_quote] : **recipients)
    {
        for (auto* session : users_.sessions(recipient))
        {
            if (session == this)
            {
                continue;
            }
            auto const queued = session->enqueue_message(omit_quote ? quote->without_quote : notification, conversation, message);
            chat::diagnostics::log("layer=server event=notification_enqueue connection={} user={} conversation={} message_id={} queued={} depth={}",
                                   session->connection_id_,
                                   recipient,
                                   conversation,
                                   message,
                                   queued,
                                   session->outgoing_messages_.size());
            realtime = queued || realtime;
        }
    }
    co_return realtime ? notification_result::kDelivered : notification_result::kSkipped;
}

boost::capy::task<void> chat_session::run()
{
    chat::diagnostics::log("layer=server event=connection_open connection={}", connection_id_);
    co_await exchange_messages();
    chat::diagnostics::log(
        "layer=server event=connection_end connection={} user={} queued={}", connection_id_, user_id_.value_or(0), outgoing_messages_.size());
    if (user_id_)
    {
        if (!device_.empty() &&
            std::ranges::none_of(users_.sessions(*user_id_), [this](auto* other) { return other != this && other->device_ == device_; }))
        {
            auto paused = co_await database_.run([this](sqlite_database& db) { return pause_device_uploads(db, *user_id_, device_); });
            if (!paused)
            {
                spdlog::warn("could not pause disconnected uploads (SQLite {})", paused.error().code);
            }
        }
        users_.remove(*user_id_, *this);
        if (users_.sessions(*user_id_).empty())
        {
            co_await publish_presence(false);
        }
    }
}

boost::capy::io_task<> chat_session::send_notification()
{
    auto message = std::move(outgoing_messages_.front());
    outgoing_messages_.pop_front();
    auto [ec] = co_await connection_.send_text(message.payload);
    chat::diagnostics::log("layer=server event=notification_write connection={} user={} conversation={} message_id={} code={}",
                           connection_id_,
                           user_id_.value_or(0),
                           message.conversation,
                           message.message_id,
                           ec.value());
    co_return ec;
}

boost::capy::io_task<bool> chat_session::service_connection_during_request()
{
    while (exchanging_request_ && !revoked_)
    {
        auto operation = outgoing_messages_.empty() ? connection_.wait_for_activity() : send_notification();
        auto [ec] = co_await std::move(operation);
        if (ec)
        {
            connection_.close();
            co_return {std::error_code{}, false};
        }
    }
    if (revoked_in_flight_)
    {
        co_await close_revoked();
        co_return {std::error_code{}, false};
    }
    co_return {std::error_code{}, true};
}

boost::capy::task<void> chat_session::close_revoked()
{
    if (std::string json; !json_rpc_notification("login_session_revoked", json_rpc_no_params{}).get(json))
    {
        co_await connection_.send_text(json);
    }
    co_await connection_.close_gracefully(WSLAY_CODE_NORMAL_CLOSURE);
}

boost::capy::task<void> chat_session::exchange_messages()
{
    std::string response;
    for (;;)
    {
        if (revoked_)
        {
            co_await close_revoked();
            co_return;
        }
        while (!outgoing_messages_.empty() && !revoked_)
        {
            auto [notification_ec] = co_await send_notification();
            if (notification_ec)
            {
                co_return;
            }
        }

        if (revoked_)
        {
            continue;
        }
        auto receive_result =
            user_id_ ? co_await connection_.receive() : co_await boost::corosio::timeout(connection_.receive(), authentication_deadline_);
        auto& [ec, message] = receive_result;
        if (ec == std::errc::interrupted)
        {
            continue;
        }
        if (ec || message.message_type == websocket_message::type::kClose)
        {
            break;
        }

        json_rpc_request request;
        auto rpc_error = parse_json_rpc_request(message.payload, request, response);
        std::int64_t trace_id = 0;
        if (chat::diagnostics::enabled())
        {
            auto const* end = request.id.json.data() + request.id.json.size();
            auto const [ptr, parse_id_error] = std::from_chars(request.id.json.data(), end, trace_id);
            if (parse_id_error != std::errc{} || ptr != end)
            {
                trace_id = 0;
            }
            chat::diagnostics::log("layer=server event=request_read connection={} user={} request_id={} bytes={} parse_code={}",
                                   connection_id_,
                                   user_id_.value_or(0),
                                   trace_id,
                                   message.payload.size(),
                                   static_cast<int>(rpc_error));
        }
        if (rpc_error)
        {
            break;
        }

        if (response.empty())
        {
            exchanging_request_ = true;
            if (user_id_)
            {
                auto dispatch = [&]() -> boost::capy::io_task<simdjson::error_code>
                {
                    auto const result = co_await dispatch_request(request, response);
                    exchanging_request_ = false;
                    connection_.interrupt_receive();
                    co_return {std::error_code{}, result};
                };
                auto [join_error, result, connected] = co_await boost::capy::when_all(dispatch(), service_connection_during_request());
                if (join_error || !connected)
                {
                    break;
                }
                rpc_error = result;
            }
            else
            {
                rpc_error = co_await dispatch_request(request, response);
                exchanging_request_ = false;
            }
        }

        if (revoked_ && request.method != "logout_session" && request.method != "delete_account")
        {
            response.clear();
            continue;
        }
        if (rpc_error)
        {
            break;
        }
        if (response.empty())
        {
            continue;
        }

        auto [send_ec] = co_await connection_.send_text(response);
        chat::diagnostics::log("layer=server event=response_write connection={} user={} request_id={} code={}",
                               connection_id_,
                               user_id_.value_or(0),
                               trace_id,
                               send_ec.value());
        if (send_ec)
        {
            break;
        }
    }
}

chat_session::route const* chat_session::find_route(std::string_view method)
{
    static constexpr route kRoutes[] = {
        {"authenticate", &chat_session::handle_authenticate, true},
        {"resume_session", &chat_session::handle_authenticate, true},
        {"register", &chat_session::handle_register, true},
        {"list_login_sessions", &chat_session::handle_list_login_sessions},
        {"revoke_login_session", &chat_session::handle_login_management},
        {"revoke_other_login_sessions", &chat_session::handle_login_management},
        {"logout_session", &chat_session::handle_login_management},
        {"change_password", &chat_session::handle_change_password},
        {"delete_account", &chat_session::handle_delete_account},
        {"send_friend_request", &chat_session::handle_contact_change},
        {"respond_friend_request", &chat_session::handle_contact_change},
        {"get_friend_requests", &chat_session::handle_get_friend_requests},
        {"remove_contact", &chat_session::handle_contact_change},
        {"begin_avatar_upload", &chat_session::handle_begin_avatar_upload},
        {"upload_avatar_chunk", &chat_session::handle_avatar},
        {"finish_avatar_upload", &chat_session::handle_avatar},
        {"cancel_avatar_upload", &chat_session::handle_avatar},
        {"get_avatar", &chat_session::handle_get_avatar},
        {"clear_avatar", &chat_session::handle_avatar},
        {"edit_message", &chat_session::handle_update_message},
        {"delete_message", &chat_session::handle_update_message},
        {"set_message_reaction", &chat_session::handle_message_reaction},
        {"mark_conversations_read", &chat_session::handle_bulk_read},
        {"get_user_profile", &chat_session::handle_user_profile},
        {"set_user_profile", &chat_session::handle_user_profile},
        {"set_notification_level", &chat_session::handle_conversation_preference},
        {"set_unread_mark", &chat_session::handle_conversation_preference},
        {"set_conversation_pinned", &chat_session::handle_conversation_preference},
        {"clear_history", &chat_session::handle_conversation_view},
        {"hide_conversation", &chat_session::handle_conversation_view},
        {"create_conversation_folder", &chat_session::handle_conversation_folder},
        {"rename_conversation_folder", &chat_session::handle_conversation_folder},
        {"delete_conversation_folder", &chat_session::handle_conversation_folder},
        {"reorder_conversation_folder", &chat_session::handle_conversation_folder},
        {"move_conversation_to_folder", &chat_session::handle_conversation_folder},
        {"set_friend_remark", &chat_session::handle_contact_settings},
        {"move_friend", &chat_session::handle_contact_settings},
        {"create_friend_group", &chat_session::handle_contact_settings},
        {"rename_friend_group", &chat_session::handle_contact_settings},
        {"delete_friend_group", &chat_session::handle_contact_settings},
        {"get_contacts", &chat_session::handle_get_contacts},
        {"open_direct_conversation", &chat_session::handle_create_conversation},
        {"create_group", &chat_session::handle_create_conversation},
        {"create_channel", &chat_session::handle_create_channel},
        {"list_channels", &chat_session::handle_list_channels},
        {"subscribe_channel", &chat_session::handle_change_channel},
        {"unsubscribe_channel", &chat_session::handle_change_channel},
        {"delete_channel", &chat_session::handle_change_channel},
        {"get_members", &chat_session::handle_get_members},
        {"get_group_invite", &chat_session::handle_group_invite},
        {"create_group_invite", &chat_session::handle_group_invite},
        {"revoke_group_invite", &chat_session::handle_group_invite},
        {"join_group", &chat_session::handle_group_invite},
        {"set_group_join_approval", &chat_session::handle_group_join_request},
        {"get_group_join_requests", &chat_session::handle_group_join_request},
        {"respond_group_join_request", &chat_session::handle_group_join_request},
        {"set_group_member_mute", &chat_session::handle_group_management},
        {"set_group_mute", &chat_session::handle_group_management},
        {"dissolve_group", &chat_session::handle_group_management},
        {"set_group_admin", &chat_session::handle_group_management},
        {"rename_group", &chat_session::handle_group_management},
        {"invite_group_members", &chat_session::handle_group_management},
        {"leave_group", &chat_session::handle_group_management},
        {"transfer_group_owner", &chat_session::handle_group_management},
        {"remove_group_member", &chat_session::handle_group_management},
        {"pin_group_message", &chat_session::handle_group_management},
        {"unpin_group_message", &chat_session::handle_group_management},
        {"set_group_announcement", &chat_session::handle_group_management},
        {"set_group_description", &chat_session::handle_group_management},
        {"get_conversations", &chat_session::handle_get_conversations},
        {"set_draft", &chat_session::handle_drafts},
        {"get_drafts", &chat_session::handle_drafts},
        {"block_user", &chat_session::handle_user_blocks},
        {"unblock_user", &chat_session::handle_user_blocks},
        {"list_blocked_users", &chat_session::handle_user_blocks},
        {"set_message_bookmark", &chat_session::handle_message_bookmarks},
        {"get_message_bookmark", &chat_session::handle_message_bookmarks},
        {"list_message_bookmarks", &chat_session::handle_message_bookmarks},
        {"get_poll", &chat_session::handle_poll},
        {"vote_poll", &chat_session::handle_poll},
        {"close_poll", &chat_session::handle_poll},
        {"get_poll_voters", &chat_session::handle_poll},
        {"get_forwarded_messages", &chat_session::handle_bundle},
        {"get_messages", &chat_session::handle_get_messages},
        {"search_messages", &chat_session::handle_get_messages},
        {"search_all_messages", &chat_session::handle_search_all_messages},
        {"message_search_scopes", &chat_session::handle_message_search_scopes},
        {"get_presence", &chat_session::handle_get_presence},
        {"mark_read", &chat_session::handle_mark_read},
        {"set_typing", &chat_session::handle_set_typing},
        {"begin_attachment", &chat_session::handle_attachment},
        {"confirm_attachment", &chat_session::handle_attachment},
        {"pause_attachment", &chat_session::handle_attachment},
        {"resume_attachment", &chat_session::handle_attachment},
        {"query_attachment", &chat_session::handle_attachment},
        {"cancel_attachment", &chat_session::handle_attachment},
        {"get_attachment", &chat_session::handle_get_attachment},
        {"send_message", &chat_session::handle_send_message},
        {"finish_attachment", &chat_session::handle_send_message},
        {"search_users", &chat_session::handle_search_users},
    };
    auto const found = std::ranges::find(kRoutes, method, &route::method);
    return found == std::ranges::end(kRoutes) ? nullptr : found;
}

boost::capy::task<simdjson::error_code> chat_session::dispatch_request(json_rpc_request& request, std::string& response)
{
    if (login_id_)
    {
        auto const now = epoch_milliseconds();
        if (revoked_ || now >= login_expires_)
        {
            invalidate_login();
            co_return simdjson::SUCCESS;
        }
        if (now >= next_login_touch_)
        {
            auto activity = co_await run_db([id = login_id_, now](sqlite_database& db) { return touch_login(db, id, now); });
            if (!activity || revoked_)
            {
                invalidate_login();
                co_return simdjson::SUCCESS;
            }
            next_login_touch_ = now + kLoginActivityIntervalMs;
        }
    }
    if (!request.id.present)
    {
        co_return simdjson::SUCCESS;
    }
    auto const* found = find_route(request.method);
    if (!found)
    {
        co_return serialize_json_rpc_method_not_found(std::move(request.id), response);
    }
    if (!found->public_method && !user_id_)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kAuthenticationRequired, "Authentication required", std::move(request.id), response);
    }
    auto task = (this->*found->handle)(request, response);
    co_return co_await std::move(task);
}

void chat_session::publish_conversation_removed(std::int64_t conversation, std::span<std::int64_t const> recipients)
{
    if (std::string event; !recipients.empty() && !conversation_removed(conversation).get(event))
    {
        for (auto user : recipients)
        {
            publish_to_user(user, event);
        }
    }
}

boost::capy::task<void> chat_session::publish_conversation_changed(std::int64_t conversation)
{
    if (std::string json; !conversation_changed(conversation).get(json))
    {
        co_await publish_conversation(conversation, std::move(json));
    }
}
