#ifndef CHAT_SRC_CHAT_SESSION_HPP
#define CHAT_SRC_CHAT_SESSION_HPP

#include <chrono>
#include <cstdint>
#include <deque>
#include <expected>
#include <list>
#include <optional>
#include <span>
#include <stop_token>
#include <string>
#include <type_traits>
#include <utility>

#include <boost/capy/ex/async_event.hpp>
#include <boost/capy/ex/executor_ref.hpp>
#include <boost/capy/task.hpp>
#include <sqlite3.h>
#include "database.hpp"
#include "json_rpc.hpp"
#include "login_session_store.hpp"
#include "timestamp.hpp"
#include "online_users.hpp"
#include "sqlite_database.hpp"
#include "websocket.hpp"

class invite_attempts;
class blocking_worker;
class database;
class s3_objects;
enum class message_change_rejection;
enum class send_access;

namespace chat
{
struct conversation_view_event;
}
struct quoted_notification;
struct account_deletion;
struct multipart_upload;

class chat_session
{
   public:
    chat_session(websocket_connection& connection,
                 online_users& users,
                 invite_attempts& invite_attempts,
                 blocking_worker& passwords,
                 database& storage,
                 s3_objects& objects,
                 std::chrono::steady_clock::time_point authentication_deadline);

    boost::capy::task<void> run();
    bool enqueue_message(std::string message, std::int64_t conversation = 0, std::int64_t message_id = 0);

   private:
    boost::capy::task<void> exchange_messages();
    boost::capy::io_task<> send_notification();
    boost::capy::io_task<> send_reply();
    boost::capy::task<bool> sign_in();
    boost::capy::io_task<> serve_requests();
    boost::capy::io_task<> wait_for_request();
    boost::capy::task<void> close_revoked();
    simdjson::error_code update_avatar_upload(simdjson::ondemand::document& document, json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> get_avatar_chunk(simdjson::ondemand::document& document,
                                                             json_rpc_request& request,
                                                             std::string& response);
    using handler = boost::capy::task<simdjson::error_code> (chat_session::*)(json_rpc_request&, std::string&);
    enum class request_access
    {
        kWrite,
        kRead,
        kExclusive,
        kSignIn
    };
    struct route
    {
        std::string_view method;
        handler handle;
        request_access access = request_access::kWrite;
    };
    struct pending_request
    {
        json_rpc_request request;
        chat_session::route const* route = nullptr;
        std::int64_t trace_id = 0;
    };
    static route const* find_route(std::string_view method);
    boost::capy::task<simdjson::error_code> dispatch_request(pending_request& pending, std::string& response);
    simdjson::error_code accept_request(std::string payload);
    boost::capy::task<void> execute_request(pending_request pending, bool reading);
    void start_requests(boost::capy::executor_ref executor, std::stop_token const& stop);
    void invalidate_login();
    void publish_login_changes(std::span<std::int64_t const> revoked);
    boost::capy::task<simdjson::error_code> handle_login_management(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_change_password(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_list_login_sessions(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_delete_account(json_rpc_request& request, std::string& response);
    boost::capy::task<void> publish_account_deletion(account_deletion const& deletion);

    template <class TFunction>
    auto run_db(TFunction job)
    {
        return database_.run(guarded(std::move(job)));
    }

    template <class TFunction>
    auto read_db(TFunction job)
    {
        return database_.read(guarded(std::move(job)));
    }

    template <class TFunction>
    auto guarded(TFunction job) const
    {
        return [id = login_id_, job = std::move(job)](sqlite_database& db) mutable -> std::invoke_result_t<TFunction&, sqlite_database&>
        {
            auto active = login_active(db, id, epoch_milliseconds());
            if (!active)
            {
                return std::unexpected(active.error());
            }
            if (!*active)
            {
                return std::unexpected(sqlite_error{SQLITE_AUTH, "Login session no longer valid"});
            }
            return job(db);
        };
    }
    static std::error_code password_queue_error(blocking_worker::unavailable reason);
    static simdjson::error_code password_failure(std::error_code error, json_rpc_request& request, std::string& response);
    static simdjson::error_code message_change_failure(message_change_rejection rejection, json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_authenticate(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_contact_change(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_get_friend_requests(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> download_attachment(simdjson::ondemand::document& doc, json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> grant_attachment_part(
        multipart_upload& t, int number, std::string_view etag, json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_attachment(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_get_attachment(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_user_profile(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_avatar(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_begin_avatar_upload(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_get_avatar(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_sync(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_conversation_folder(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_conversation_preference(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_conversation_view(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_drafts(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_user_blocks(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_contact_settings(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_get_contacts(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_bots(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_publish_keys(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_create_channel(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_list_channels(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_change_channel(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_create_conversation(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_get_members(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_group_management(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_group_invite(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_group_join_request(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_message_bookmarks(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_poll(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_bundle(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_get_messages(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_search_all_messages(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_message_search_scopes(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_get_presence(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_bulk_read(json_rpc_request& request, std::string& response);
    boost::capy::task<> publish_read(std::int64_t conversation, std::int64_t message, bool personal);
    boost::capy::task<simdjson::error_code> handle_mark_read(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_set_typing(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_register(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_update_message(json_rpc_request& request, std::string& response);
    boost::capy::task<simdjson::error_code> handle_message_reaction(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_send_message(json_rpc_request& request, std::string& response);

    boost::capy::task<simdjson::error_code> handle_search_users(json_rpc_request& request, std::string& response);

    void publish_personal_view(chat::conversation_view_event const& view);
    boost::capy::task<void> publish_presence(bool online);

    struct sent_message
    {
        std::int64_t conversation;
        bool deleted;
        bool attachment;
        bool member;
        std::string json;
    };
    boost::capy::task<std::expected<std::optional<sent_message>, sqlite_error>> find_sent_message(std::int64_t client_id);
    enum class notification_result
    {
        kSkipped,
        kDelivered,
        kDenied,
        kFailed
    };
    void publish_conversation_removed(std::int64_t conversation, std::span<std::int64_t const> recipients);
    boost::capy::task<void> publish_conversation_changed(std::int64_t conversation);
    boost::capy::task<notification_result> publish_conversation(std::int64_t conversation,
                                                                std::string notification,
                                                                bool require_sender_permission = false,
                                                                std::int64_t message = 0,
                                                                quoted_notification const* quote = nullptr);
    boost::capy::task<void> publish_join_request(std::int64_t conversation, std::int64_t user, std::string state);

    void publish_to_user(std::int64_t user, std::string const& message);

    websocket_connection& connection_;
    online_users& users_;
    invite_attempts& invite_attempts_;
    blocking_worker& passwords_;
    database& database_;
    s3_objects& objects_;
    std::chrono::steady_clock::time_point authentication_deadline_;
    std::optional<std::int64_t> user_id_;
    std::int64_t login_id_ = 0;
    std::int64_t login_expires_ = 0;
    std::int64_t next_login_touch_ = 0;
    bool revoked_ = false;
    bool signing_out_ = false;
    bool writing_ = false;
    std::size_t reads_ = 0;
    boost::capy::async_event request_finished_;
    std::list<pending_request> requests_;
    struct outgoing_reply
    {
        std::string payload;
        std::int64_t trace_id;
    };
    std::list<outgoing_reply> replies_;
    std::string username_;
    struct outgoing_notification
    {
        std::string payload;
        std::int64_t conversation;
        std::int64_t message_id;
    };
    std::deque<outgoing_notification> outgoing_messages_;
    std::uint64_t connection_id_;
    std::string device_;
    struct avatar_upload
    {
        std::int64_t id;
        std::int64_t size;
        std::string content;
        std::int64_t group = 0;
        std::int64_t bot = 0;
    };
    std::optional<avatar_upload> avatar_upload_;
};

#endif
