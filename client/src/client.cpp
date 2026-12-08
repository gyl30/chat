#include <atomic>
#include <chrono>
#include <algorithm>
#include <cstdint>
#include <deque>
#include <expected>
#include <functional>
#include <future>
#include <limits>
#include <memory>
#include <mutex>
#include <optional>
#include <random>
#include <string>
#include <string_view>
#include <thread>
#include <stop_token>
#include <unordered_map>
#include <utility>

#include <boost/capy/ex/run_async.hpp>
#include <boost/capy/ex/work_guard.hpp>
#include <boost/capy/task.hpp>
#include <boost/corosio/io_context.hpp>

#include <chat/client.hpp>
#include <chat/detail/base64.hpp>

#include "websocket.hpp"
#include "attachment_files.hpp"
#include "blocking_worker.hpp"
#include "diagnostic_log.hpp"
#include "rpc_payload.hpp"
#include <filesystem>

namespace chat
{
struct login_session_list
{
    std::vector<login_session> sessions;
};

namespace
{

namespace dom = simdjson::dom;

using detail::encode_request;
using detail::find_field;
using detail::make_params;
using detail::integer_field;
using detail::make_error;
using detail::read_fields;
using detail::read_member;
using detail::read_payload;
using detail::request_params;

using response_handler = std::function<void(std::expected<dom::element, error>)>;

}

class client::impl
{
   public:
    enum class connection_state
    {
        kDisconnected,
        kConnecting,
        kConnected,
    };

    explicit impl(std::string directory)
        : transfer_directory_(std::move(directory)),
          websocket_(io_context_),
          work_(boost::capy::make_work_guard(io_context_.get_executor())),
          network_thread_([this] { io_context_.run(); })
    {
    }

    ~impl()
    {
        suppress_callbacks_.store(true);

        std::promise<void> stopped;
        auto stopped_future = stopped.get_future();
        boost::capy::run_async(io_context_.get_executor())(shutdown(&stopped));
        stopped_future.wait();

        work_.reset();
        network_thread_.join();
    }

    static avatar_state read_avatar(dom::element response)
    {
        avatar_state value;
        dom::object fields;
        if (!response.get(fields))
        {
            detail::read_flat_avatar(fields, value);
        }
        return value;
    }

    static message read_receipt(dom::element response)
    {
        message value;
        read_payload(response, value);
        bool hidden = false;
        read_member(find_field(response, "hidden"), hidden);
        value.acknowledgement_only = hidden;
        return value;
    }

    template <class T>
    static T read_params(dom::object fields)
    {
        T value{};
        read_fields(fields, value);
        return value;
    }

    template <class THandler, class... TArgs>
    void notify(THandler const& registered, TArgs&&... args)
    {
        THandler handler;
        {
            std::lock_guard lock(handler_mutex_);
            handler = registered;
        }
        if (handler && !suppress_callbacks_.load())
        {
            handler(std::forward<TArgs>(args)...);
        }
    }

    void report_error(error const& value) { notify(error_handler_, value); }

    void fail_pending(error value)
    {
        auto pending = std::move(pending_);
        pending_.clear();
        for (auto& [id, handler] : pending)
        {
            if (suppress_callbacks_.load())
            {
                return;
            }
            diagnostics::log("layer=sdk event=request_ended connection={} request_id={} kind={}",
                             connection_id_, id, static_cast<int>(value.kind));
            handler(std::unexpected(value));
        }
    }

    void send_request(std::string method, request_params params, response_handler handler)
    {
        if (suppress_callbacks_.load())
        {
            return;
        }
        if (state_ != connection_state::kConnected || closing_)
        {
            handler(std::unexpected(make_error(error_kind::kTransport, "Not connected")));
            return;
        }

        auto const id = next_request_id_++;
        auto payload = encode_request(method, params, id);
        if (!payload)
        {
            handler(std::unexpected(payload.error()));
            return;
        }
        diagnostics::log("layer=sdk event=request_enqueue connection={} request_id={} method={} bytes={}",
                         connection_id_, id, method, payload->size());
        pending_.emplace(id, std::move(handler));
        outgoing_.push_back({id, std::move(*payload)});
        websocket_.interrupt_receive();
    }

    void receive(std::string const& payload)
    {
        dom::object object;
        if (response_parser_.parse(payload).get(object))
        {
            diagnostics::log("layer=sdk event=frame_rejected connection={} bytes={}", connection_id_, payload.size());
            report_error(make_error(error_kind::kProtocol, "Invalid JSON-RPC message"));
            return;
        }

        auto id_value = find_field(object, "id");
        if (!id_value)
        {
            receive_notification(object);
            return;
        }

        receive_response(object, *id_value);
    }

    void receive_notification(dom::object object)
    {
        std::string_view method_name;
        dom::object fields;
        if (object["method"].get(method_name) || object["params"].get(fields))
        {
            report_error(make_error(error_kind::kProtocol, "Invalid JSON-RPC notification"));
            return;
        }
        if (method_name == "login_session_revoked" || method_name == "login_sessions_changed")
        {
            auto const revoked = method_name == "login_session_revoked";
            if (revoked)
            {
                forget_login();
                closing_ = true;
                outgoing_.clear();
                websocket_.cancel();
                stop_file_transfers();
            }
            notify(revoked ? login_revoked_handler_ : login_sessions_changed_handler_);
            return;
        }

        if (method_name == "message" || method_name == "message_updated")
        {
            auto notification = read_params<message>(fields);
            diagnostics::log("layer=sdk event=notification_decoded method={} connection={} user={} conversation={} sender={} message_id={} bytes={}",
                             method_name, connection_id_, account_, notification.conversation, notification.from, notification.id, notification.text.size());
            retire_published_attachment(notification);
            notify(method_name == "message_updated" ? message_updated_handler_ : message_handler_, std::move(notification));
            return;
        }
        if (method_name == "message_bookmark_changed")
        {
            notify(bookmark_changed_handler_, integer_field(fields, "message").value_or(0));
            return;
        }
        if (method_name == "poll_updated")
        {
            notify(poll_change_handler_, read_params<poll_update>(fields));
            return;
        }
        if (method_name == "reaction")
        {
            notify(reaction_handler_, read_params<reaction_update>(fields));
            return;
        }
        if (method_name == "read")
        {
            struct read_event
            {
                std::int64_t conversation = 0, user = 0, message = 0;
            };
            auto const event = read_params<read_event>(fields);
            notify(read_handler_, event.conversation, event.user, event.message);
            return;
        }
        if (method_name == "typing")
        {
            notify(typing_handler_, read_params<typing_event>(fields));
            return;
        }
        if (method_name == "presence")
        {
            notify(presence_handler_, read_params<presence>(fields));
            return;
        }
        if (method_name == "contacts_changed" || method_name == "friendship")
        {
            notify(method_name == "friendship" ? friendship_handler_ : contacts_changed_handler_);
            return;
        }
        if (method_name == "profile_changed")
        {
            notify(profile_handler_, integer_field(fields, "user").value_or(0));
            return;
        }
        if (method_name == "conversation_view")
        {
            notify(view_handler_, read_params<conversation_view_event>(fields));
            return;
        }
        if (method_name == "conversation")
        {
            struct conversation_event
            {
                std::int64_t conversation = 0;
                bool removed = false;
            };
            auto const event = read_params<conversation_event>(fields);
            if (event.removed && outbox_account_ && journal_.is_open())
            {
                if (auto e = journal_.exec("UPDATE text_outbox SET rejection=?,reply=NULL WHERE user=? AND conversation=?",
                                           kConversationUnavailable,
                                           outbox_account_,
                                           event.conversation);
                    e)
                {
                    report_error(outbox_error("无法更新不可用会话的待发送消息"));
                }
                if (auto items = read_pending_texts())
                {
                    for (auto& item : *items)
                    {
                        if (item.conversation == event.conversation)
                        {
                            notify(outbox_handler_, std::move(item));
                        }
                    }
                }
            }
            notify(conversation_handler_, event.conversation, event.removed);
            return;
        }
        if (method_name == "join_request")
        {
            notify(join_request_handler_, read_params<group_join_request_event>(fields));
            return;
        }
        if (method_name == "avatar")
        {
            struct avatar_event
            {
                std::int64_t user = 0;
                avatar_state avatar;
            };
            auto const event = read_params<avatar_event>(fields);
            notify(avatar_handler_, event.user, event.avatar);
            return;
        }
        report_error(make_error(error_kind::kProtocol, "Invalid JSON-RPC notification"));
    }

    void receive_response(dom::object object, dom::element const& id_value)
    {
        auto const id = read_payload<std::int64_t>(id_value).value_or(0);
        auto pending = pending_.find(id);
        if (pending == pending_.end())
        {
            return;
        }

        auto handler = std::move(pending->second);
        pending_.erase(pending);
        if (suppress_callbacks_.load())
        {
            return;
        }

        if (auto result = find_field(object, "result"))
        {
            diagnostics::log("layer=sdk event=response_parse connection={} request_id={} result=ok", connection_id_, id);
            handler(*result);
            return;
        }
        struct rpc_error
        {
            std::int64_t code = 0;
            std::string message;
        };
        rpc_error failure;
        if (auto value = find_field(object, "error"))
        {
            read_payload(*value, failure);
        }
        diagnostics::log("layer=sdk event=response_parse connection={} request_id={} result=rpc_error code={}", connection_id_, id, failure.code);
        handler(std::unexpected(make_error(error_kind::kRpc, std::move(failure.message), static_cast<int>(failure.code))));
    }

    boost::capy::task<> open(std::string url)
    {
        if (state_ != connection_state::kDisconnected)
        {
            report_error(make_error(error_kind::kTransport, "Connection already open"));
            co_return;
        }

        if (endpoint_ != url)
        {
            outbox_account_ = 0;
            login_username_.clear();
            login_token_.clear();
        }
        endpoint_ = url;
        transfer_stop_ = std::stop_source{};
        state_ = connection_state::kConnecting;
        closing_ = false;

        auto [connect_ec] = co_await websocket_.connect(url);
        if (connect_ec)
        {
            websocket_.close();
            state_ = connection_state::kDisconnected;
            if (!closing_)
            {
                report_error(make_error(error_kind::kTransport, connect_ec.message()));
            }
            closing_ = false;
            co_return;
        }

        if (closing_)
        {
            websocket_.close();
            state_ = connection_state::kDisconnected;
            closing_ = false;
            co_return;
        }

        state_ = connection_state::kConnected;
        ++connection_id_;
        diagnostics::log("layer=sdk event=connection_open connection={}", connection_id_);
        notify(connected_handler_);

        std::optional<std::error_code> connection_error;
        for (;;)
        {
            while (!outgoing_.empty() && !closing_)
            {
                auto message = std::move(outgoing_.front());
                outgoing_.pop_front();
                auto [send_ec] = co_await websocket_.send_text(message.payload);
                diagnostics::log("layer=sdk event=request_write connection={} request_id={} code={}", connection_id_, message.id, send_ec.value());
                if (send_ec)
                {
                    connection_error = send_ec;
                    break;
                }
            }

            if (closing_ || connection_error)
            {
                break;
            }

            auto receive_result = co_await websocket_.receive();
            auto& [receive_ec, message] = receive_result;
            if (receive_ec)
            {
                if (receive_ec == std::errc::interrupted)
                {
                    continue;
                }
                connection_error = receive_ec;
                break;
            }
            if (message.message_type == detail::websocket_message::type::kClose)
            {
                break;
            }
            receive(message.payload);
        }

        if (connection_error && !closing_)
        {
            while (!closing_ && !suppress_callbacks_.load())
            {
                auto message = websocket_.take_pending_message();
                if (!message)
                {
                    break;
                }
                if (message->message_type == detail::websocket_message::type::kText)
                {
                    receive(message->payload);
                }
            }
        }
        diagnostics::log("layer=sdk event=connection_end connection={} pending={} code={}",
                         connection_id_, pending_.size(), connection_error.value_or(std::error_code{}).value());
        websocket_.close();
        outgoing_.clear();
        state_ = connection_state::kDisconnected;
        stop_file_transfers();
        fail_pending(make_error(error_kind::kTransport, "Connection closed"));
        deferred_text_conversations_.clear();

        if (connection_error && !closing_)
        {
            report_error(make_error(error_kind::kTransport, connection_error->message()));
        }
        closing_ = false;
        notify(disconnected_handler_);
    }

    boost::capy::task<> close(bool keep_local_account)
    {
        if (!keep_local_account)
        {
            outbox_account_ = 0;
        }
        if (state_ != connection_state::kDisconnected)
        {
            closing_ = true;
            websocket_.cancel();
        }
        co_return;
    }

    boost::capy::task<> shutdown(std::promise<void>* stopped)
    {
        closing_ = true;
        websocket_.cancel();
        stop_file_transfers();
        stopped->set_value();
        co_return;
    }

    void forget_login()
    {
        if (journal_.is_open() && !login_token_.empty())
        {
            if (auto error = journal_.exec("DELETE FROM login_credentials WHERE username=? AND token=?", login_username_, login_token_); error)
            {
                report_error(outbox_error("无法清理本地登录凭证"));
            }
        }
        login_username_.clear();
        login_token_.clear();
    }

    boost::capy::task<> authenticate(
        std::string username, std::optional<std::string> password, std::string device_name, std::string client_type, authenticate_handler handler)
    {
        request_params params;
        if (!account_)
        {
            if (username != outbox_username_)
            {
                outbox_account_ = 0;
            }
            journal_ = {};
            auto db = detail::open_transfer_journal(transfer_directory_, endpoint_);
            if (!db && db.error().kind == error_kind::kLocalStorage)
            {
                handler(std::unexpected(std::move(db.error())));
                co_return;
            }
            if (db)
            {
                if (auto secret = detail::installation_secret(*db))
                {
                    params.add("device_secret", std::move(*secret));
                    journal_ = std::move(*db);
                }
            }
        }
        auto const resuming = !password;
        if (resuming)
        {
            if ((login_username_ != username || login_token_.empty()) && journal_.is_open())
            {
                auto saved = journal_.prepare("SELECT token FROM login_credentials WHERE username=?", username);
                if (saved)
                {
                    if (auto row = saved->step(); row && *row)
                    {
                        login_token_ = saved->column_text(0);
                        login_username_ = username;
                    }
                }
            }
            if (login_username_ != username || login_token_.empty())
            {
                handler(std::unexpected(make_error(error_kind::kRpc, "No saved login session", kLoginSessionInvalid)));
                co_return;
            }
            params.add("token", login_token_);
        }
        else
        {
            params.add("username", username);
            params.add("password", std::move(*password));
            if (!device_name.empty())
            {
                params.add("device_name", std::move(device_name));
            }
            if (!client_type.empty())
            {
                params.add("client_type", std::move(client_type));
            }
        }
        send_request(resuming ? "resume_session" : "authenticate",
                     std::move(params),
                     [this, resuming, username = std::move(username), handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             if (resuming && response.error().kind == error_kind::kRpc && response.error().code == kLoginSessionInvalid)
                             {
                                 forget_login();
                             }
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         authentication_result value;
                         read_payload(*response, value);
                         if (value.authenticated)
                         {
                             if (!resuming)
                             {
                                 read_member(find_field(*response, "token"), login_token_);
                                 login_username_ = username;
                                 if (journal_.is_open())
                                 {
                                     if (auto error = journal_.exec(R"SQL(
                                         INSERT INTO login_credentials(username,token) VALUES(?,?)
                                         ON CONFLICT(username) DO UPDATE SET token=excluded.token
                                     )SQL",
                                                                    login_username_,
                                                                    login_token_);
                                         error)
                                     {
                                         report_error(outbox_error("无法保存登录凭证，仅在本次运行中保留"));
                                     }
                                 }
                             }
                             account_ = value.user;
                             outbox_account_ = value.user;
                             outbox_username_ = std::move(username);
                         }
                         handler(value);
                         if (value.authenticated)
                         {
                             send_next_text();
                         }
                     });
        co_return;
    }

    boost::capy::task<> list_login_sessions(login_sessions_handler handler)
    {
        co_await request_page<login_session_list>("list_login_sessions",
                                                  {},
                                                  [handler = std::move(handler)](std::expected<login_session_list, error> result)
                                                  {
                                                      if (!result)
                                                      {
                                                          handler(std::unexpected(std::move(result.error())));
                                                          return;
                                                      }
                                                      handler(std::move(result->sessions));
                                                  });
    }

    boost::capy::task<> logout_session(group_action_handler handler)
    {
        send_request("logout_session",
                     {},
                     [this, handler = std::move(handler)](auto reply) mutable
                     {
                         forget_login();
                         if (!reply)
                         {
                             handler(std::unexpected(std::move(reply.error())));
                         }
                         else
                         {
                             handler(true);
                         }
                     });
        co_return;
    }

    boost::capy::task<> register_user(std::string username, std::string password, register_handler handler)
    {
        request_params params;
        params.add("username", std::move(username));
        params.add("password", std::move(password));

        send_request("register",
                     std::move(params),
                     [handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         handler(integer_field(*response, "user").value_or(0));
                     });

        co_return;
    }

    boost::capy::task<> get_conversations(std::optional<conversation_cursor> before, conversations_handler handler, bool include_hidden)
    {
        request_params params;
        if (before)
        {
            params.add("before", *before);
        }
        if (include_hidden)
        {
            params.add("include_hidden", true);
        }
        co_await request_page<conversations_result>("get_conversations", std::move(params), std::move(handler));
    }

    boost::capy::task<> open_direct_conversation(std::int64_t user, conversation_handler handler)
    {
        send_request("open_direct_conversation",
                     make_params("user", user),
                     [handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         handler(integer_field(*response, "conversation").value_or(0));
                     });
        co_return;
    }

    boost::capy::task<> create_group(std::string title, std::vector<std::int64_t> members, conversation_handler handler)
    {
        send_request("create_group",
                     make_params("title", std::move(title), "members", std::move(members)),
                     [handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         handler(integer_field(*response, "conversation").value_or(0));
                     });
        co_return;
    }

    boost::capy::task<> get_members(std::int64_t conversation, members_handler handler)
    {
        co_await request_field<std::vector<conversation_member>>("get_members", make_params("conversation", conversation), "members", std::move(handler));
    }

    boost::capy::task<> group_invite(std::string method, std::int64_t conversation, group_invite_handler handler)
    {
        co_await request_field<std::optional<std::string>>(std::move(method), make_params("conversation", conversation), "token", std::move(handler));
    }

    boost::capy::task<> join_group(std::string token, group_join_handler handler)
    {
        co_await request_page<group_join_result>("join_group", make_params("token", std::move(token)), std::move(handler));
    }

    boost::capy::task<> get_group_join_requests(std::int64_t conversation, std::optional<std::int64_t> before, group_join_requests_handler handler)
    {
        request_params params = make_params("conversation", conversation);
        if (before)
        {
            params.add("before", *before);
        }
        co_await request_page<group_join_requests_result>("get_group_join_requests", std::move(params), std::move(handler));
    }

    boost::capy::task<> request_bool(std::string method, request_params params, char const* field, std::function<void(std::expected<bool, error>)> handler)
    {
        co_await request_field<bool>(std::move(method), std::move(params), field, std::move(handler));
    }

    boost::capy::task<> group_action(std::string method, request_params params, group_action_handler handler)
    {
        return request_bool(std::move(method), std::move(params), "changed", std::move(handler));
    }

    template <class TPage, class THandler>
    boost::capy::task<> request_page(std::string method, request_params params, THandler handler)
    {
        send_request(std::move(method),
                     std::move(params),
                     [handler = std::move(handler)](auto r)
                     {
                         if (!r)
                         {
                             handler(std::unexpected(r.error()));
                             return;
                         }
                         TPage page{};
                         read_payload(*r, page);
                         handler(std::move(page));
                     });
        co_return;
    }

    template <class TValue, class THandler>
    boost::capy::task<> request_field(std::string method, request_params params, char const* key, THandler handler)
    {
        send_request(std::move(method),
                     std::move(params),
                     [key, handler = std::move(handler)](auto r)
                     {
                         if (!r)
                         {
                             handler(std::unexpected(r.error()));
                             return;
                         }
                         TValue value{};
                         read_member(find_field(*r, key), value);
                         handler(std::move(value));
                     });
        co_return;
    }

    boost::capy::task<> get_presence(presences_handler handler)
    {
        co_await request_field<std::vector<presence>>("get_presence", {}, "users", std::move(handler));
    }

    boost::capy::task<> get_messages(std::int64_t conversation,
                                     std::optional<std::int64_t> before,
                                     messages_handler handler,
                                     std::optional<std::int64_t> after,
                                     std::optional<std::string> query = {},
                                     std::optional<std::int64_t> around = {},
                                     std::optional<message_category> category = {},
                                     bool capture_unread = false,
                                     std::optional<std::int64_t> limit = {})
    {
        request_params params;
        params.add("conversation", conversation);
        if (before)
        {
            params.add("before", *before);
        }

        if (after)
        {
            params.add("after", *after);
        }
        if (around)
        {
            params.add("around", *around);
        }
        if (query)
        {
            params.add("query", std::move(*query));
        }
        if (category)
        {
            params.add("category", category_name(*category));
        }
        if (limit)
        {
            params.add("limit", *limit);
        }
        if (capture_unread)
        {
            params.add("capture_unread", true);
        }
        send_request(query && !category ? "search_messages" : "get_messages",
                     std::move(params),
                     [this, conversation, before, after, around, category, handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         messages_result page;
                         read_payload(*response, page);
                         for (auto const& item : page.messages)
                         {
                             retire_published_attachment(item);
                         }
                         diagnostics::log("layer=sdk event=history_decoded connection={} user={} conversation={} before={} after={} around={} category={} rows={}",
                                          connection_id_,
                                          account_,
                                          conversation,
                                          before.value_or(0),
                                          after.value_or(0),
                                          around.value_or(0),
                                          category ? category_name(*category) : "",
                                          page.messages.size());
                         handler(std::move(page));
                     });

        co_return;
    }

    static request_params text_params(pending_text const& item)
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

    static error outbox_error(std::string message) { return make_error(error_kind::kLocalStorage, std::move(message)); }

    std::expected<std::vector<pending_text>, error> read_pending_texts()
    {
        return read_text_rows(journal_.prepare(
            "SELECT client,conversation,COALESCE(reply,0),created,body,rejection,markdown,mention_all FROM text_outbox WHERE user=? ORDER BY rowid",
            outbox_account_));
    }

    std::expected<std::vector<pending_text>, error> read_ready_texts()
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
        append_conversations(sending_texts_);
        append_conversations(deferred_text_conversations_);
        blocked += ']';
        return read_text_rows(journal_.prepare(R"SQL(
            SELECT client,conversation,COALESCE(reply,0),created,body,rejection,markdown,mention_all
            FROM text_outbox
            WHERE rowid IN (
                SELECT min(rowid) FROM text_outbox
                WHERE user=?1 AND rejection=0 AND conversation NOT IN (SELECT value FROM json_each(?2))
                GROUP BY conversation
            )
            ORDER BY rowid
        )SQL",
                                               outbox_account_,
                                               std::string_view(blocked)));
    }

    std::expected<std::vector<pending_text>, error> read_text_rows(std::expected<sqlite_statement, sqlite_error> query)
    {
        if (!query)
        {
            return std::unexpected(outbox_error("无法读取本地待发送消息"));
        }
        std::vector<pending_text> items;
        for (;;)
        {
            auto row = query->step();
            if (!row)
            {
                return std::unexpected(outbox_error("无法读取本地待发送消息"));
            }
            if (!*row)
            {
                return items;
            }
            auto const id = query->column_int64(0);
            auto const conversation = query->column_int64(1);
            auto const active = sending_texts_.find(conversation);
            bool const sending = active != sending_texts_.end() && active->second == id;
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

    void send_next_text()
    {
        if (account_ == 0 || account_ != outbox_account_ || !journal_.is_open() || closing_ || state_ != connection_state::kConnected ||
            suppress_callbacks_.load())
        {
            return;
        }
        auto items = read_ready_texts();
        if (!items)
        {
            report_error(items.error());
            return;
        }
        for (auto& item : *items)
        {
            if (!deferred_text_conversations_.contains(item.conversation) && sending_texts_.try_emplace(item.conversation, item.client_id).second)
            {
                send_pending_text(std::move(item));
            }
        }
    }

    void send_pending_text(pending_text item)
    {
        item.state = outbox_state::kSending;
        notify(outbox_handler_, item);
        diagnostics::log("layer=sdk event=outbox_attempt connection={} user={} conversation={} client_id={}",
                         connection_id_, account_, item.conversation, item.client_id);
        auto params = text_params(item);
        send_request("send_message",
                     std::move(params),
                     [this, user = account_, item = std::move(item)](auto response) mutable
                     {
                         sending_texts_.erase(item.conversation);
                         if (response)
                         {
                             auto value = read_receipt(*response);
                             if (!journal_.exec("DELETE FROM text_outbox WHERE user=? AND client=?", user, item.client_id))
                             {
                                 diagnostics::log("layer=sdk event=outbox_removed user={} conversation={} client_id={} message_id={}",
                                                  user, item.conversation, item.client_id, value.id);
                                 notify(message_handler_, std::move(value));
                                 send_next_text();
                                 return;
                             }
                             diagnostics::log("layer=sdk event=outbox_removal_failed user={} conversation={} client_id={} message_id={}",
                                              user, item.conversation, item.client_id, value.id);
                             report_error(outbox_error("服务器已确认消息，但无法清理本地待发送记录"));
                         }
                         else if (response.error().kind == error_kind::kRpc)
                         {
                             auto const code = response.error().code;
                             if (!journal_.exec(R"SQL(UPDATE text_outbox SET rejection=?1,
                                           reply=CASE WHEN ?1=?5 THEN NULL ELSE reply END
                                           WHERE user=?2 AND conversation=?3
                                           AND (client=?4 OR (?1 IN (?5,?6) AND rejection=0)))SQL",
                                                code,
                                                user,
                                                item.conversation,
                                                item.client_id,
                                                kConversationUnavailable,
                                                kGroupSpeechMuted))
                             {
                                 diagnostics::log("layer=sdk event=outbox_rejected user={} conversation={} client_id={} code={}",
                                                  user, item.conversation, item.client_id, code);
                                 if (auto rows = read_pending_texts())
                                 {
                                     for (auto& row : *rows)
                                     {
                                         if (row.conversation == item.conversation && row.rejection == code)
                                         {
                                             notify(outbox_handler_, std::move(row));
                                         }
                                     }
                                 }
                                 send_next_text();
                                 return;
                             }
                             report_error(outbox_error("无法保存消息的拒绝状态"));
                         }
                         else if (response.error().kind != error_kind::kTransport)
                         {
                             report_error(response.error());
                         }
                         diagnostics::log("layer=sdk event=outbox_unknown user={} conversation={} client_id={}",
                                          user, item.conversation, item.client_id);
                         deferred_text_conversations_.emplace(item.conversation, item.client_id);
                         item.state = outbox_state::kQueued;
                         notify(outbox_handler_, std::move(item));
                         send_next_text();
                     });
    }

    boost::capy::task<> save_draft(std::int64_t user, compose_draft value, outbox_operation_handler done)
    {
        if (user <= 0 || user != outbox_account_ || value.conversation <= 0 || value.revision <= 0 || value.reply < 0)
        {
            done(std::unexpected(outbox_error("无法保存草稿")));
            co_return;
        }
        auto const error = value.text.empty() && !value.reply && !value.options.markdown && !value.options.mention_all
                               ? journal_.exec("DELETE FROM compose_drafts WHERE user=? AND conversation=?", user, value.conversation)
                               : journal_.exec(R"SQL(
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
        done(error ? std::unexpected(outbox_error("无法保存草稿，请检查本地存储")) : std::expected<void, chat::error>{});
    }

    boost::capy::task<> load_drafts(std::int64_t user, drafts_handler done)
    {
        if (user <= 0 || user != outbox_account_)
        {
            done(std::unexpected(outbox_error("无法读取草稿")));
            co_return;
        }
        auto query = journal_.prepare("SELECT conversation,revision,reply,body,markdown,mention_all FROM compose_drafts WHERE user=?", user);
        if (!query)
        {
            done(std::unexpected(outbox_error("无法读取草稿")));
            co_return;
        }
        std::vector<compose_draft> drafts;
        for (;;)
        {
            auto row = query->step();
            if (!row)
            {
                done(std::unexpected(outbox_error("无法读取草稿")));
                co_return;
            }
            if (!*row)
            {
                done(std::move(drafts));
                co_return;
            }
            drafts.push_back({query->column_int64(0),
                              query->column_int64(1),
                              query->column_int64(2),
                              std::string(query->column_text(3)),
                              {query->column_int64(4) != 0, query->column_int64(5) != 0}});
        }
    }

    boost::capy::task<> queue_text(pending_text item, std::int64_t draft_revision, outbox_operation_handler handler)
    {
        if (outbox_account_ == 0)
        {
            handler(std::unexpected(make_error(error_kind::kTransport, "Not authenticated")));
            co_return;
        }
        if (item.conversation <= 0 || item.client_id <= 0 || item.reply_to < 0 || item.text.empty() || item.text.contains('\0'))
        {
            handler(std::unexpected(make_error(error_kind::kRpc, "Invalid params", -32602)));
            co_return;
        }
        auto payload = encode_request("send_message", text_params(item), std::numeric_limits<std::int64_t>::max());
        if (!payload)
        {
            handler(std::unexpected(payload.error()));
            co_return;
        }
        item.created = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
        auto transaction = sqlite_transaction::begin_immediate(journal_);
        if (!transaction ||
            journal_.exec(
                "INSERT INTO text_outbox(user,client,conversation,body,reply,created,markdown,mention_all) VALUES(?,?,?,?,NULLIF(?,0),?,?,?)",
                outbox_account_,
                item.client_id,
                item.conversation,
                item.text,
                item.reply_to,
                item.created,
                int(item.options.markdown),
                int(item.options.mention_all)) ||
            (draft_revision &&
             journal_.exec(
                 "DELETE FROM compose_drafts WHERE user=? AND conversation=? AND revision=?", outbox_account_, item.conversation, draft_revision)) ||
            transaction->commit())
        {
            handler(std::unexpected(outbox_error("无法保存待发送消息，请检查本地存储")));
            co_return;
        }

        diagnostics::log("layer=sdk event=outbox_commit user={} conversation={} client_id={} bytes={}",
                         outbox_account_, item.conversation, item.client_id, item.text.size());
        handler({});
        notify(outbox_handler_, std::move(item));
        send_next_text();
    }

    boost::capy::task<> list_texts(pending_texts_handler handler)
    {
        if (outbox_account_ == 0)
        {
            handler(std::unexpected(outbox_error("无法读取本地待发送消息")));
            co_return;
        }
        auto items = read_pending_texts();
        if (!items || !account_ || std::ranges::none_of(*items, [](auto const& item) { return item.rejection == kGroupSpeechMuted; }))
        {
            handler(std::move(items));
            co_return;
        }
        co_await request_page<std::vector<message_search_scope>>(
            "message_search_scopes",
            {},
            message_search_scopes_handler{
                [this, user = outbox_account_, items = std::move(*items), handler = std::move(handler)](auto scopes) mutable
                {
                    if (scopes && user == outbox_account_)
                    {
                        for (auto const& item : items)
                        {
                            if (item.rejection == kGroupSpeechMuted &&
                                std::ranges::find(*scopes, item.conversation, &message_search_scope::id) == scopes->end())
                            {
                                if (auto e =
                                        journal_.exec("UPDATE text_outbox SET rejection=?1,reply=NULL WHERE user=?2 AND client=?3 AND rejection=?4",
                                                      kConversationUnavailable,
                                                      user,
                                                      item.client_id,
                                                      kGroupSpeechMuted);
                                    e)
                                {
                                    handler(std::unexpected(outbox_error("无法更新不可用会话的待发送消息")));
                                    return;
                                }
                            }
                        }
                        handler(read_pending_texts());
                    }
                    else
                    {
                        handler(std::move(items));
                    }
                }});
    }

    boost::capy::task<> change_text(std::int64_t id, bool discard, outbox_operation_handler handler)
    {
        if (outbox_account_ == 0 || (!discard && account_ == 0) ||
            std::ranges::any_of(sending_texts_, [id](auto const& active) { return active.second == id; }))
        {
            handler(std::unexpected(outbox_error("当前无法操作这条待发送消息")));
            co_return;
        }
        if (journal_.exec(discard ? "DELETE FROM text_outbox WHERE user=? AND client=?"
                                  : "UPDATE text_outbox SET rejection=0 WHERE user=? AND client=? AND rejection<>0",
                          outbox_account_,
                          id) ||
            journal_.changes() == 0)
        {
            handler(std::unexpected(outbox_error("无法更新本地待发送消息")));
            co_return;
        }
        if (discard)
        {
            std::erase_if(deferred_text_conversations_, [id](auto const& head) { return head.second == id; });
        }
        handler({});
        send_next_text();
    }

    struct upload_job
    {
        pending_attachment task;
        detail::inspected_file file;
        std::stop_source stop;
        bool putting = false;
        message_result_handler handler;
        progress_handler progress;
    };
    using job_ptr = std::shared_ptr<upload_job>;
    static error file_queue_error(blocking_worker::unavailable) { return make_error(error_kind::kFileTransfer, "附件工作线程繁忙，请稍后继续"); }
    bool retire_published_attachment(message const& receipt, std::optional<std::int64_t> size = std::nullopt)
    {
        if (!size && receipt.attachment)
        {
            size = receipt.attachment->size;
        }
        if (account_ == 0 || receipt.from != account_ || !receipt.client_id || !size || !journal_.is_open())
        {
            return false;
        }

        if (auto e = journal_.exec("DELETE FROM tasks WHERE user=? AND client=? AND conversation=? AND size=?",
                                   account_, *receipt.client_id, receipt.conversation, *size);
            e)
        {
            diagnostics::log("layer=sdk event=attachment_task_removal_failed user={} client_id={} message_id={} code={}",
                             account_, *receipt.client_id, receipt.id, e.code);
            report_error(make_error(error_kind::kFileTransfer, "无法清理已发送的本地上传记录"));
            return false;
        }
        else if (journal_.changes() != 0)
        {
            diagnostics::log("layer=sdk event=attachment_task_removed user={} client_id={} message_id={}",
                             account_, *receipt.client_id, receipt.id);
        }
        return true;
    }

    void end_upload(job_ptr const& job, std::expected<message, error> result)
    {
        auto it = uploads_.find(job->task.client_id);
        if (it == uploads_.end() || it->second != job)
        {
            return;
        }
        uploads_.erase(it);
        if (suppress_callbacks_)
        {
            return;
        }
        if (result)
        {
            retire_published_attachment(*result, job->file.size);
        }
        else if (!job->stop.stop_requested() && state_ == connection_state::kConnected && !closing_)
        {
            send_request("pause_attachment", make_params("upload", job->task.client_id), [](auto) {});
        }
        job->handler(std::move(result));
    }
    void accept_file_message(job_ptr const& job, dom::element const& response) { end_upload(job, read_receipt(response)); }
    boost::capy::task<> transfer_part(job_ptr job, std::string url, int number, std::int64_t offset, std::int64_t length)
    {
        if (job->stop.stop_requested())
        {
            co_return;
        }
        job->putting = true;
        auto const client_id = job->task.client_id;
        auto result = co_await file_worker_.run(
            [&] { return detail::put_part(url, job->task.path, job->file, offset, length, job->stop.get_token(), client_id, number); }, file_queue_error);
        job->putting = false;
        diagnostics::log("layer=sdk event=part_put client_id={} upload={} part={} part_size={} ok={}", client_id, client_id, number, length, bool(result));
        if (job->stop.stop_requested() || suppress_callbacks_)
        {
            end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "上传已暂停")));
            co_return;
        }
        if (!result)
        {
            end_upload(job, std::unexpected(result.error()));
            co_return;
        }
        send_request("confirm_attachment",
                     make_params("upload", job->task.client_id, "number", number, "etag", *result),
                     [this, job](auto r) { on_grant(job, std::move(r)); });
    }
    void on_grant(job_ptr const& job, std::expected<dom::element, error> response)
    {
        if (job->stop.stop_requested() || suppress_callbacks_)
        {
            return;
        }
        if (!response)
        {
            end_upload(job, std::unexpected(response.error()));
            return;
        }
        if (auto msg = find_field(*response, "message"))
        {
            accept_file_message(job, *msg);
            return;
        }
        struct part_grant
        {
            std::int64_t number = 0, offset = 0, length = 0, part_size = 0, part_count = 0;
            std::string url;
        };
        part_grant grant;
        read_payload(*response, grant);
        auto const n = grant.number, offset = grant.offset, length = grant.length, part_size = grant.part_size, count = grant.part_count;
        if (journal_.exec("UPDATE tasks SET touched=CAST(strftime('%s','now') AS INTEGER),part_size=?,count=?,number=?,confirmed=?,length=? WHERE "
                          "user=? AND client=?",
                          part_size,
                          count,
                          n,
                          offset,
                          length,
                          account_,
                          job->task.client_id))
        {
            end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "无法保存分片进度")));
            return;
        }
        if (job->progress)
        {
            job->progress(offset, job->file.size);
        }
        diagnostics::log("layer=sdk event=part_progress user={} client_id={} next_part={} confirmed={} size={}",
                         account_, job->task.client_id, n, offset, job->file.size);
        if (n)
        {
            boost::capy::run_async(io_context_.get_executor())(
                transfer_part(job, std::move(grant.url), static_cast<int>(n), offset, length));
            return;
        }
        request_params params = make_params("upload", job->task.client_id);
        if (job->task.reply_to)
        {
            params.add("reply_to", job->task.reply_to);
        }
        send_request("finish_attachment",
                     std::move(params),
                     [this, job](auto r)
                     {
                         if (job->stop.stop_requested())
                         {
                             return;
                         }
                         if (!r)
                         {
                             end_upload(job, std::unexpected(r.error()));
                             return;
                         }
                         accept_file_message(job, *r);
                     });
    }
    struct upload_record
    {
        std::string checksum;
        bool resuming;
    };

    std::expected<upload_record, char const*> prepare_upload_record(pending_attachment const& task, std::int64_t size, std::int64_t stamp)
    {
        if (journal_.exec("INSERT OR IGNORE INTO tasks(user,client,conversation,path,size,stamp,reply,checksum) VALUES(?,?,?,?,?,?,?,'')",
                          account_,
                          task.client_id,
                          task.conversation,
                          task.path,
                          size,
                          stamp,
                          task.reply_to))
        {
            return std::unexpected("无法保存上传任务");
        }
        auto query =
            journal_.prepare("SELECT path,conversation,size,stamp,checksum,part_size FROM tasks WHERE user=? AND client=?", account_, task.client_id);
        if (!query)
        {
            return std::unexpected("无法读取上传记录");
        }
        auto row = query->step();
        if (!row || !*row)
        {
            return std::unexpected("上传记录不可用");
        }
        if (query->column_text(0) != task.path || query->column_int64(1) != task.conversation || query->column_int64(2) != size ||
            query->column_int64(3) != stamp)
        {
            return std::unexpected("原文件已变更，无法继续上传");
        }
        return upload_record{std::string(query->column_text(4)), query->column_int64(5) > 0};
    }

    boost::capy::task<> send_file(pending_attachment task, message_result_handler handler, progress_handler progress)
    {
        if (!journal_.is_open())
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
            co_return;
        }
        if (!account_ || uploads_.contains(task.client_id))
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "尚未登录或任务正在上传")));
            co_return;
        }
        std::error_code path_error;
        auto absolute = std::filesystem::absolute(task.path, path_error);
        if (path_error)
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法定位原文件")));
            co_return;
        }
        task.path = absolute.string();
        auto job = std::make_shared<upload_job>();
        job->task = std::move(task);
        job->handler = std::move(handler);
        job->progress = std::move(progress);
        auto const& t = job->task;
        uploads_.emplace(t.client_id, job);
        auto fail = [&](std::string msg) { end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, std::move(msg)))); };
        auto fp = detail::file_snapshot(t.path);
        if (!fp)
        {
            fail(fp.error().message);
            co_return;
        }
        auto saved = prepare_upload_record(t, fp->first, fp->second);
        if (!saved)
        {
            fail(saved.error());
            co_return;
        }
        auto file = co_await file_worker_.run([&] { return detail::inspect_file(t.path, job->stop.get_token()); }, file_queue_error);
        if (job->stop.stop_requested() || suppress_callbacks_)
        {
            co_return;
        }
        if (!file)
        {
            end_upload(job, std::unexpected(file.error()));
            co_return;
        }
        if (file->size != fp->first || file->stamp != fp->second || (!saved->checksum.empty() && file->checksum != saved->checksum))
        {
            fail("原文件已变更，无法继续上传");
            co_return;
        }
        job->file = std::move(*file);
        if (journal_.exec("UPDATE tasks SET checksum=?,reply=? WHERE user=? AND client=?", job->file.checksum, t.reply_to, account_, t.client_id))
        {
            fail("无法保存文件校验信息");
            co_return;
        }
        if (saved->resuming)
        {
            diagnostics::log("layer=sdk event=attachment_resume user={} conversation={} client_id={}", account_, t.conversation, t.client_id);
            send_request("resume_attachment", make_params("upload", t.client_id), [this, job](auto r) { on_grant(job, std::move(r)); });
            co_return;
        }
        diagnostics::log("layer=sdk event=attachment_begin user={} conversation={} client_id={} bytes={} sha256={}",
                         account_, t.conversation, t.client_id, job->file.size, job->file.checksum);
        send_request("begin_attachment",
                     make_params("conversation",
                                 t.conversation,
                                 "client_id",
                                 t.client_id,
                                 "size",
                                 job->file.size,
                                 "filename",
                                 t.filename,
                                 "media_type",
                                 job->file.media,
                                 "checksum",
                                 job->file.checksum),
                     [this, job](auto r) { on_grant(job, std::move(r)); });
    }
    boost::capy::task<> restore_attachments(pending_attachments_handler handler)
    {
        std::vector<pending_attachment> records;
        std::vector<std::size_t> awaiting_receipts;
        if (!account_)
        {
            handler(std::unexpected(make_error(error_kind::kTransport, "Not authenticated")));
            co_return;
        }
        if (!journal_.is_open())
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
            co_return;
        }
        auto q = journal_.prepare(
            "SELECT client,conversation,path,size,reply,confirmed,part_size>0 AND number=0 AND confirmed=size FROM tasks WHERE user=? ORDER BY client",
            account_);
        if (!q)
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法读取上传任务")));
            co_return;
        }
        for (;;)
        {
            auto row = q->step();
            if (!row)
            {
                handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法读取上传任务")));
                co_return;
            }
            if (!*row)
            {
                break;
            }
            auto path = std::string(q->column_text(2));
            auto name = std::filesystem::path(path).filename().string();
            if (q->column_int64(6))
            {
                awaiting_receipts.push_back(records.size());
            }
            records.push_back({q->column_int64(0),
                               q->column_int64(1),
                               q->column_int64(3),
                               q->column_int64(4),
                               q->column_int64(5),
                               std::move(path),
                               std::move(name)});
        }
        if (awaiting_receipts.empty())
        {
            handler(std::move(records));
            co_return;
        }

        struct restore_result
        {
            std::vector<pending_attachment> records;
            std::size_t outstanding;
            pending_attachments_handler handler;
        };
        auto restored = std::make_shared<restore_result>(
            restore_result{std::move(records), awaiting_receipts.size(), std::move(handler)});
        auto const user = account_;
        for (auto const index : awaiting_receipts)
        {
            send_request("query_attachment",
                         make_params("upload", restored->records[index].client_id),
                         [this, restored, index, user](auto response)
                         {
                             auto& task = restored->records[index];
                             auto wrapped = response && account_ == user ? find_field(*response, "message") : std::nullopt;
                             if (wrapped && !wrapped->is_null() && retire_published_attachment(read_receipt(*wrapped), task.size))
                             {
                                 task.client_id = 0;
                             }
                             if (--restored->outstanding == 0)
                             {
                                 std::erase_if(restored->records, [](auto const& item) { return item.client_id == 0; });
                                 restored->handler(std::move(restored->records));
                             }
                         });
        }
        co_return;
    }
    boost::capy::task<> interrupt_attachment(std::int64_t id, bool cancel, group_action_handler handler)
    {
        if (!journal_.is_open())
        {
            handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
            co_return;
        }
        if (auto it = uploads_.find(id); it != uploads_.end())
        {
            auto job = it->second;
            job->stop.request_stop();
            if (!job->putting)
            {
                end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "上传已暂停")));
            }
        }
        send_request(cancel ? "cancel_attachment" : "pause_attachment",
                     make_params("upload", id),
                     [this, id, cancel, handler = std::move(handler)](auto r)
                     {
                         if (!r && !(r.error().kind == error_kind::kRpc && r.error().code == -32008))
                         {
                             handler(std::unexpected(r.error()));
                             return;
                         }
                         if (cancel && journal_.exec("DELETE FROM tasks WHERE user=? AND client=?", account_, id))
                         {
                             handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法清理上传记录")));
                             return;
                         }
                         diagnostics::log("layer=sdk event={} user={} client_id={}",
                                          cancel ? "attachment_cancelled" : "attachment_paused", account_, id);
                         handler(true);
                     });
        co_return;
    }
    static void complete_download(detail::download_trace trace, attachment_handler const& handler,
                                  detail::file_result<std::string> result, detail::download_statistics statistics = {})
    {
        diagnostics::log("layer=sdk event=download_end transfer={} conversation={} message_id={} item={} bytes={} ok={} checksum_validated={} error_kind={} code={}",
                         trace.id, trace.conversation, trace.message, trace.item, statistics.bytes, bool(result), statistics.checksum_validated,
                         result ? -1 : static_cast<int>(result.error().kind), result ? 0 : result.error().code);
        if (handler)
        {
            handler(std::move(result));
        }
    }
    boost::capy::task<> save_download(detail::download_trace trace,
                                      std::string url,
                                      std::string checksum,
                                      std::int64_t size,
                                      std::string target,
                                      attachment_handler handler,
                                      std::stop_token stop,
                                      download_options options)
    {
        detail::download_statistics statistics;
        auto result = co_await file_worker_.run([&] { return detail::download_file(url, size, checksum, target, stop, options, trace, statistics); },
                                                file_queue_error);
        complete_download(trace, suppress_callbacks_ ? attachment_handler{} : std::move(handler), std::move(result), statistics);
    }
    boost::capy::task<> get_attachment(
        std::int64_t conversation, std::int64_t message, std::int64_t item, std::string target, std::int64_t limit,
        attachment_handler handler, download_options options)
    {
        static std::atomic_uint64_t next_transfer_id{};
        detail::download_trace const trace{diagnostics::enabled() ? ++next_transfer_id : 0, conversation, message, item};
        auto params = make_params("conversation", conversation, "message", message);
        if (item)
        {
            params.add("item", item);
        }
        diagnostics::log("layer=sdk event=download_start transfer={} conversation={} message_id={} item={} connection={} request_id={}",
                         trace.id, conversation, message, item, connection_id_, state_ == connection_state::kConnected && !closing_ ? next_request_id_ : 0);
        send_request(
            "get_attachment",
            std::move(params),
            [this, trace, target = std::move(target), limit, handler = std::move(handler), options = std::move(options),
             stop = transfer_stop_.get_token()](auto r) mutable
            {
                if (stop.stop_requested() || (options.control && options.control->cancelled()))
                {
                    complete_download(trace, handler, std::unexpected(make_error(error_kind::kFileTransfer, "下载已取消或连接已断开")));
                    return;
                }
                if (!r)
                {
                    complete_download(trace, handler, std::unexpected(r.error()));
                    return;
                }
                struct download_grant
                {
                    std::int64_t size = 0;
                    std::string url, checksum;
                };
                download_grant grant;
                read_payload(*r, grant);
                if (grant.size > limit)
                {
                    complete_download(trace, handler, std::unexpected(make_error(error_kind::kFileTransfer, "附件过大")));
                    return;
                }
                boost::capy::run_async(io_context_.get_executor())(save_download(trace,
                                                                                 std::move(grant.url),
                                                                                 std::move(grant.checksum),
                                                                                 grant.size,
                                                                                 std::move(target),
                                                                                 std::move(handler),
                                                                                 std::move(stop),
                                                                                 std::move(options)));
            });
        co_return;
    }
    void stop_file_transfers()
    {
        transfer_stop_.request_stop();
        account_ = 0;
        auto const jobs = uploads_;
        for (auto const& [id, job] : jobs)
        {
            job->stop.request_stop();
            if (!job->putting)
            {
                end_upload(job, std::unexpected(make_error(error_kind::kTransport, "连接已断开，上传已暂停")));
            }
        }
    }
    boost::capy::task<> set_message_reaction(std::int64_t conversation, std::int64_t id, std::string emoji, reaction_result_handler handler)
    {
        co_await request_page<reaction_update>(
            "set_message_reaction", make_params("conversation", conversation, "message", id, "emoji", std::move(emoji)), std::move(handler));
    }

    boost::capy::task<> request_message(std::string method, request_params params, message_result_handler handler)
    {
        send_request(std::move(method),
                     std::move(params),
                     [handler = std::move(handler)](auto result) mutable
                     {
                         if (!result)
                         {
                             handler(std::unexpected(std::move(result.error())));
                             return;
                         }
                         handler(read_receipt(*result));
                     });
        co_return;
    }

    boost::capy::task<> search_users(std::string query, users_handler handler)
    {
        co_await request_field<std::vector<user>>("search_users", make_params("query", std::move(query)), "users", std::move(handler));
    }

    boost::capy::task<> change_friendship(std::string method, request_params params, friendship_handler handler)
    {
        co_await request_page<friendship_result>(std::move(method), std::move(params), std::move(handler));
    }

    boost::capy::task<> get_friend_requests(friend_requests_handler handler)
    {
        co_await request_page<friend_requests_result>("get_friend_requests", {}, std::move(handler));
    }

    boost::capy::task<> clear_history(std::int64_t conversation, std::int64_t through, mark_read_handler handler)
    {
        co_await request_field<std::int64_t>("clear_history", make_params("conversation", conversation, "through", through), "through", std::move(handler));
    }

    boost::capy::task<> mark_read(std::int64_t conversation, std::int64_t message_id, mark_read_handler handler)
    {
        co_await request_field<std::int64_t>("mark_read", make_params("conversation", conversation, "message", message_id), "message", std::move(handler));
    }

    struct avatar_upload_job
    {
        std::int64_t upload = 0;
        std::string data;
        std::size_t offset = 0;
        avatar_state_handler handler;
    };

    void fail_avatar_upload(std::shared_ptr<avatar_upload_job> const& job, error value)
    {
        if (job->upload > 0)
        {
            send_request("cancel_avatar_upload", make_params("upload", job->upload), [](auto) {});
        }
        job->handler(std::unexpected(std::move(value)));
    }

    void upload_avatar_next(std::shared_ptr<avatar_upload_job> job)
    {
        if (job->offset == job->data.size())
        {
            send_request("finish_avatar_upload",
                         make_params("upload", job->upload),
                         [this, job](auto response)
                         {
                             if (!response)
                             {
                                 fail_avatar_upload(job, std::move(response.error()));
                                 return;
                             }
                             job->handler(read_avatar(*response));
                         });
            return;
        }
        auto count = std::min(kAvatarChunkSize, job->data.size() - job->offset);
        send_request(
            "upload_avatar_chunk",
            make_params(
                "upload", job->upload, "offset", job->offset, "data", detail::encode_base64(std::string_view(job->data).substr(job->offset, count))),
            [this, job, count](auto response)
            {
                if (!response)
                {
                    fail_avatar_upload(job, std::move(response.error()));
                    return;
                }
                job->offset += count;
                upload_avatar_next(job);
            });
    }

    boost::capy::task<> set_avatar(std::string data, avatar_state_handler handler, std::int64_t group)
    {
        if (suppress_callbacks_.load())
        {
            co_return;
        }
        if (data.empty() || data.size() > kMaxAvatarSize)
        {
            handler(std::unexpected(make_error(error_kind::kProtocol, "Avatar size must be between 1 byte and 1 MiB")));
            co_return;
        }
        auto job = std::make_shared<avatar_upload_job>();
        job->data = std::move(data);
        job->handler = std::move(handler);
        request_params params = make_params("size", job->data.size());
        if (group)
        {
            params.add("conversation", group);
        }
        send_request("begin_avatar_upload",
                     std::move(params),
                     [this, job](auto response)
                     {
                         if (!response)
                         {
                             fail_avatar_upload(job, std::move(response.error()));
                             return;
                         }
                         job->upload = integer_field(*response, "upload").value_or(0);
                         upload_avatar_next(job);
                     });
        co_return;
    }

    struct avatar_download_job
    {
        avatar value;
        avatar_handler handler;
    };

    void download_avatar_next(std::shared_ptr<avatar_download_job> job)
    {
        send_request("get_avatar",
                     make_params(job->value.conversation ? "conversation" : "user",
                                 job->value.conversation ? job->value.conversation : job->value.user,
                                 "revision",
                                 job->value.state.revision,
                                 "offset",
                                 job->value.data.size()),
                     [this, job](auto response)
                     {
                         if (!response)
                         {
                             job->handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         struct avatar_chunk
                         {
                             avatar_state avatar;
                             std::string data, media_type;
                             bool has_more = false;
                         };
                         avatar_chunk chunk;
                         read_payload(*response, chunk);
                         if (chunk.avatar.revision != job->value.state.revision || !chunk.avatar.present)
                         {
                             job->handler(avatar{job->value.user, job->value.conversation, chunk.avatar, {}, {}});
                             return;
                         }
                         job->value.state = chunk.avatar;
                         job->value.media_type = std::move(chunk.media_type);
                         job->value.data.append(detail::decode_base64(chunk.data).value_or(std::string{}));
                         if (chunk.has_more)
                         {
                             download_avatar_next(job);
                         }
                         else
                         {
                             job->handler(std::move(job->value));
                         }
                     });
    }

    boost::capy::task<> get_avatar(std::int64_t user, std::int64_t revision, avatar_handler handler, std::int64_t group = 0)
    {
        auto job = std::make_shared<avatar_download_job>();
        job->value.user = user;
        job->value.conversation = group;
        job->value.state.revision = revision;
        job->handler = std::move(handler);
        download_avatar_next(job);
        co_return;
    }

    boost::capy::task<> clear_avatar(avatar_state_handler handler, std::int64_t group)
    {
        request_params params;
        if (group)
        {
            params.add("conversation", group);
        }
        send_request("clear_avatar",
                     std::move(params),
                     [handler = std::move(handler)](auto response) mutable
                     {
                         if (!response)
                         {
                             handler(std::unexpected(std::move(response.error())));
                             return;
                         }
                         handler(read_avatar(*response));
                     });
        co_return;
    }

    std::string transfer_directory_, endpoint_;
    sqlite_database journal_;
    std::string login_username_, login_token_;
    std::int64_t account_ = 0;
    std::int64_t outbox_account_ = 0;
    std::string outbox_username_;
    std::unordered_map<std::int64_t, std::int64_t> sending_texts_;
    std::unordered_map<std::int64_t, std::int64_t> deferred_text_conversations_;
    outbox_handler outbox_handler_;
    blocking_worker file_worker_{64, 2};
    std::stop_source transfer_stop_;
    boost::corosio::io_context io_context_{1};
    detail::websocket_client websocket_;
    boost::capy::work_guard<boost::corosio::io_context::executor_type> work_;
    std::thread network_thread_;

    std::int64_t next_request_id_ = 1;
    dom::parser response_parser_;
    std::unordered_map<std::int64_t, response_handler> pending_;
    std::unordered_map<std::int64_t, job_ptr> uploads_;
    struct outgoing_request
    {
        std::int64_t id;
        std::string payload;
    };
    std::deque<outgoing_request> outgoing_;
    std::uint64_t connection_id_ = 0;
    connection_state state_ = connection_state::kDisconnected;
    bool closing_ = false;

    std::mutex handler_mutex_;
    connection_handler connected_handler_;
    connection_handler disconnected_handler_;
    connection_handler login_revoked_handler_, login_sessions_changed_handler_;
    error_handler error_handler_;
    message_handler message_handler_;
    message_handler message_updated_handler_;
    read_handler read_handler_;
    conversation_view_handler view_handler_;
    conversation_changed_handler conversation_handler_;
    presence_handler presence_handler_;
    typing_handler typing_handler_;
    avatar_changed_handler avatar_handler_;
    reaction_handler reaction_handler_;
    poll_change_handler poll_change_handler_;
    bookmark_changed_handler bookmark_changed_handler_;
    group_join_request_handler join_request_handler_;
    connection_handler contacts_changed_handler_;
    profile_changed_handler profile_handler_;
    connection_handler friendship_handler_;
    std::atomic_bool suppress_callbacks_ = false;
};

client::client(std::string directory) : impl_(std::make_unique<impl>(std::move(directory))) {}

client::~client()
{
    if (impl_->network_thread_.get_id() == std::this_thread::get_id())
    {
        impl_->suppress_callbacks_.store(true);
        std::thread([state = std::move(impl_)] mutable { state.reset(); }).detach();
    }
}

void client::set_avatar_handler(avatar_changed_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->avatar_handler_ = std::move(handler);
}

void client::set_avatar(std::string data, avatar_state_handler handler, std::int64_t group)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->set_avatar(std::move(data), std::move(handler), group));
}

void client::get_group_avatar(std::int64_t group, std::int64_t revision, avatar_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_avatar(0, revision, std::move(handler), group));
}

void client::get_avatar(std::int64_t user, std::int64_t revision, avatar_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_avatar(user, revision, std::move(handler)));
}

void client::clear_avatar(avatar_state_handler handler, std::int64_t group)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->clear_avatar(std::move(handler), group));
}

void client::set_connected_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->connected_handler_ = std::move(handler);
}

void client::set_disconnected_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->disconnected_handler_ = std::move(handler);
}

void client::set_login_revoked_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->login_revoked_handler_ = std::move(handler);
}

void client::set_login_sessions_changed_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->login_sessions_changed_handler_ = std::move(handler);
}

void client::set_error_handler(error_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->error_handler_ = std::move(handler);
}

void client::set_message_handler(message_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->message_handler_ = std::move(handler);
}

void client::set_message_updated_handler(message_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->message_updated_handler_ = std::move(handler);
}

void client::set_bookmark_changed_handler(bookmark_changed_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->bookmark_changed_handler_ = std::move(handler);
}

void client::set_poll_change_handler(poll_change_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->poll_change_handler_ = std::move(handler);
}

void client::set_reaction_handler(reaction_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->reaction_handler_ = std::move(handler);
}

void client::set_group_join_request_handler(group_join_request_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->join_request_handler_ = std::move(handler);
}

void client::set_read_handler(read_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->read_handler_ = std::move(handler);
}

void client::set_presence_handler(presence_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->presence_handler_ = std::move(handler);
}

void client::set_typing_handler(typing_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->typing_handler_ = std::move(handler);
}

void client::connect(std::string url) { boost::capy::run_async(impl_->io_context_.get_executor())(impl_->open(std::move(url))); }

void client::close(bool keep_local_account) { boost::capy::run_async(impl_->io_context_.get_executor())(impl_->close(keep_local_account)); }

void client::authenticate(std::string username, std::string password, authenticate_handler handler, std::string device_name, std::string client_type)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->authenticate(std::move(username), std::move(password), std::move(device_name), std::move(client_type), std::move(handler)));
}

void client::resume_session(std::string username, authenticate_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->authenticate(std::move(username), {}, {}, {}, std::move(handler)));
}

void client::get_login_sessions(login_sessions_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->list_login_sessions(std::move(handler)));
}

void client::revoke_login_session(std::int64_t session, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("revoke_login_session", make_params("session", session), std::move(handler)));
}

void client::revoke_other_login_sessions(group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action("revoke_other_login_sessions", {}, std::move(handler)));
}

void client::logout_session(group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->logout_session(std::move(handler)));
}

void client::change_password(std::string current, std::string replacement, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action(
        "change_password", make_params("current_password", std::move(current), "new_password", std::move(replacement)), std::move(handler)));
}

void client::register_user(std::string username, std::string password, register_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->register_user(std::move(username), std::move(password), std::move(handler)));
}

void client::get_conversations(std::optional<conversation_cursor> before, conversations_handler handler, bool include_hidden)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_conversations(before, std::move(handler), include_hidden));
}

void client::set_notification_level(std::int64_t conversation, notification_level level, std::int64_t until, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action(
        "set_notification_level", make_params("conversation", conversation, "level", static_cast<int>(level), "until", until), std::move(handler)));
}
void client::mark_conversations_read(std::optional<std::int64_t> conversation, std::optional<std::int64_t> folder, group_action_handler handler)
{
    request_params params;
    if (conversation)
    {
        params.add("conversation", *conversation);
    }
    if (folder)
    {
        params.add("folder", *folder);
    }
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action("mark_conversations_read", std::move(params), std::move(handler)));
}

void client::set_unread_mark(std::int64_t conversation, bool marked, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_unread_mark", make_params("conversation", conversation, "marked", marked), std::move(handler)));
}
void client::create_conversation_folder(std::string name, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("create_conversation_folder", make_params("name", std::move(name)), std::move(handler)));
}

void client::rename_conversation_folder(std::int64_t folder, std::string name, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("rename_conversation_folder", make_params("folder", folder, "name", std::move(name)), std::move(handler)));
}

void client::delete_conversation_folder(std::int64_t folder, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("delete_conversation_folder", make_params("folder", folder), std::move(handler)));
}

void client::reorder_conversation_folder(std::int64_t folder, bool up, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("reorder_conversation_folder", make_params("folder", folder, "up", up), std::move(handler)));
}

void client::move_conversation_to_folder(std::int64_t conversation, std::int64_t folder, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("move_conversation_to_folder", make_params("conversation", conversation, "folder", folder), std::move(handler)));
}

void client::set_conversation_pinned(std::int64_t conversation, bool pinned, pin_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_bool(
        "set_conversation_pinned", make_params("conversation", conversation, "pinned", pinned), "pinned", std::move(handler)));
}

void client::open_direct_conversation(std::int64_t user, conversation_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->open_direct_conversation(user, std::move(handler)));
}

void client::create_group(std::string title, std::vector<std::int64_t> members, conversation_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->create_group(std::move(title), std::move(members), std::move(handler)));
}

void client::get_members(std::int64_t conversation, members_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_members(conversation, std::move(handler)));
}

void client::set_group_admin(std::int64_t conversation, std::int64_t user, bool admin, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_group_admin", make_params("conversation", conversation, "user", user, "admin", admin), std::move(handler)));
}

void client::transfer_group_owner(std::int64_t conversation, std::int64_t user, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("transfer_group_owner", make_params("conversation", conversation, "user", user), std::move(handler)));
}

void client::set_group_mute(std::int64_t conversation, bool muted, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_group_mute", make_params("conversation", conversation, "muted", muted), std::move(handler)));
}
void client::set_group_member_mute(std::int64_t conversation, std::int64_t user, std::int64_t seconds, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action(
        "set_group_member_mute", make_params("conversation", conversation, "user", user, "seconds", seconds), std::move(handler)));
}
void client::dissolve_group(std::int64_t conversation, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("dissolve_group", make_params("conversation", conversation), std::move(handler)));
}
void client::remove_group_member(std::int64_t conversation, std::int64_t user, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("remove_group_member", make_params("conversation", conversation, "user", user), std::move(handler)));
}

void client::set_conversation_view_handler(conversation_view_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->view_handler_ = std::move(handler);
}
void client::clear_history(std::int64_t conversation, std::int64_t through, mark_read_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->clear_history(conversation, through, std::move(handler)));
}
void client::hide_conversation(std::int64_t conversation, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("hide_conversation", make_params("conversation", conversation), std::move(handler)));
}
void client::set_conversation_handler(conversation_changed_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->conversation_handler_ = std::move(handler);
}

void client::rename_group(std::int64_t conversation, std::string title, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("rename_group", make_params("conversation", conversation, "title", std::move(title)), std::move(handler)));
}

void client::invite_group_members(std::int64_t conversation, std::vector<std::int64_t> members, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("invite_group_members", make_params("conversation", conversation, "members", std::move(members)), std::move(handler)));
}

void client::set_group_description(std::int64_t conversation, std::string text, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_group_description", make_params("conversation", conversation, "text", std::move(text)), std::move(handler)));
}

void client::set_group_announcement(std::int64_t conversation, std::string text, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_group_announcement", make_params("conversation", conversation, "text", std::move(text)), std::move(handler)));
}

void client::get_group_invite(std::int64_t conversation, group_invite_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_invite("get_group_invite", conversation, std::move(handler)));
}

void client::create_group_invite(std::int64_t conversation, group_invite_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_invite("create_group_invite", conversation, std::move(handler)));
}

void client::revoke_group_invite(std::int64_t conversation, group_invite_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_invite("revoke_group_invite", conversation, std::move(handler)));
}

void client::join_group(std::string token, group_join_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->join_group(std::move(token), std::move(handler)));
}

void client::set_group_join_approval(std::int64_t conversation, bool required, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_group_join_approval", make_params("conversation", conversation, "required", required), std::move(handler)));
}

void client::get_group_join_requests(std::int64_t conversation, std::optional<std::int64_t> before, group_join_requests_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_group_join_requests(conversation, before, std::move(handler)));
}

void client::respond_group_join_request(std::int64_t conversation, std::int64_t user, bool accept, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->group_action(
        "respond_group_join_request", make_params("conversation", conversation, "user", user, "accept", accept), std::move(handler)));
}

void client::leave_group(std::int64_t conversation, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("leave_group", make_params("conversation", conversation), std::move(handler)));
}

void client::pin_group_message(std::int64_t conversation, std::int64_t message, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("pin_group_message", make_params("conversation", conversation, "message", message), std::move(handler)));
}

void client::unpin_group_message(std::int64_t conversation, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("unpin_group_message", make_params("conversation", conversation), std::move(handler)));
}

void client::set_contacts_changed_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->contacts_changed_handler_ = std::move(handler);
}
void client::set_friend_remark(std::int64_t user, std::string remark, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_friend_remark", make_params("user", user, "remark", std::move(remark)), std::move(handler)));
}
void client::move_friend(std::int64_t user, std::string group, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("move_friend", make_params("user", user, "group", std::move(group)), std::move(handler)));
}
void client::create_friend_group(std::string name, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("create_friend_group", make_params("name", std::move(name)), std::move(handler)));
}
void client::rename_friend_group(std::string group, std::string name, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("rename_friend_group", make_params("group", std::move(group), "name", std::move(name)), std::move(handler)));
}
void client::delete_friend_group(std::string group, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("delete_friend_group", make_params("group", std::move(group)), std::move(handler)));
}
void client::get_contacts(contacts_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<contact_book>("get_contacts", {}, std::move(handler)));
}

void client::get_presence(presences_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_presence(std::move(handler)));
}

void client::get_messages(
    std::int64_t conversation, std::optional<std::int64_t> before, messages_handler handler, std::optional<std::int64_t> after, bool capture_unread)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->get_messages(conversation, before, std::move(handler), after, {}, {}, {}, capture_unread));
}

void client::get_categorized_history(
    std::int64_t conversation, message_category category, std::string query, std::optional<std::int64_t> before, messages_handler handler)
{
    get_categorized_history(conversation, category, std::move(query), before, {}, std::move(handler));
}

void client::get_categorized_history(std::int64_t conversation,
                                     message_category category,
                                     std::string query,
                                     std::optional<std::int64_t> before,
                                     std::optional<std::int64_t> limit,
                                     messages_handler handler)
{
    std::optional<std::string> keyword;
    if (!query.empty())
    {
        keyword.emplace(std::move(query));
    }
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->get_messages(conversation, before, std::move(handler), {}, std::move(keyword), {}, category, false, limit));
}

void client::get_messages_around(std::int64_t conversation, std::int64_t around, messages_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_messages(conversation, {}, std::move(handler), {}, {}, around));
}

void client::search_all_messages(message_search_filter const& filter, std::optional<std::int64_t> before, message_search_handler handler)
{
    request_params params;
    if (!filter.query.empty())
    {
        params.add("query", filter.query);
    }
    if (filter.category != message_category::kAll)
    {
        params.add("category", category_name(filter.category));
    }
    auto add = [&params](char const* key, std::optional<std::int64_t> value)
    {
        if (value)
        {
            params.add(key, *value);
        }
    };
    add("conversation", filter.conversation);
    add("sender", filter.sender);
    add("start", filter.start);
    add("end", filter.end);
    if (filter.mentions_me)
    {
        params.add("mentions_me", true);
    }
    if (before)
    {
        params.add("before", *before);
    }
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<message_search_page>("search_all_messages", std::move(params), std::move(handler)));
}

void client::set_message_bookmark(std::int64_t message, bool bookmarked, bookmark_state_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_page<bookmark_state>(
        "set_message_bookmark", make_params("message", message, "bookmarked", bookmarked), std::move(handler)));
}

void client::get_message_bookmark(std::int64_t message, bookmark_state_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<bookmark_state>("get_message_bookmark", make_params("message", message), std::move(handler)));
}

void client::list_message_bookmarks(std::string query, std::optional<std::int64_t> before, bookmark_page_handler handler)
{
    request_params params;
    if (!query.empty())
    {
        params.add("query", std::move(query));
    }
    if (before)
    {
        params.add("before", *before);
    }
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<bookmark_page>("list_message_bookmarks", std::move(params), std::move(handler)));
}

void client::get_message_search_scopes(message_search_scopes_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<std::vector<message_search_scope>>("message_search_scopes", {}, std::move(handler)));
}

void client::search_messages(std::int64_t conversation, std::string query, std::optional<std::int64_t> before, messages_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_messages(conversation, before, std::move(handler), {}, std::move(query)));
}

std::int64_t client::new_client_id()
{
    static std::mutex mutex;
    static std::mt19937_64 engine{std::random_device{}()};
    std::lock_guard lock(mutex);
    return static_cast<std::int64_t>((engine() >> 1U) | 1ULL);
}

void client::send_message(std::int64_t conversation,
                          std::string text,
                          outbox_operation_handler queued,
                          std::optional<std::int64_t> reply_to,
                          std::optional<std::int64_t> client_id,
                          std::int64_t draft_revision,
                          text_options options)
{
    pending_text item{
        .client_id = client_id ? *client_id : new_client_id(),
        .conversation = conversation,
        .reply_to = reply_to.value_or(0),
        .created = 0,
        .text = std::move(text),
        .options = options,
    };
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->queue_text(std::move(item), draft_revision, std::move(queued)));
}

void client::save_draft(std::int64_t user, compose_draft draft, outbox_operation_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->save_draft(user, std::move(draft), std::move(handler)));
}

void client::load_drafts(std::int64_t user, drafts_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->load_drafts(user, std::move(handler)));
}

void client::set_outbox_handler(outbox_handler handler)
{
    std::scoped_lock const lock(impl_->handler_mutex_);
    impl_->outbox_handler_ = std::move(handler);
}

void client::pending_texts(pending_texts_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->list_texts(std::move(handler)));
}

void client::retry_text(std::int64_t client_id, outbox_operation_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->change_text(client_id, false, std::move(handler)));
}

void client::discard_text(std::int64_t client_id, outbox_operation_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->change_text(client_id, true, std::move(handler)));
}

void client::send_attachment(std::int64_t conversation,
                             std::string path,
                             message_result_handler handler,
                             std::optional<std::int64_t> reply,
                             std::optional<std::int64_t> id,
                             progress_handler progress)
{
    auto name = std::filesystem::path(path).filename().string();
    pending_attachment t{id.value_or(new_client_id()), conversation, 0, reply.value_or(0), 0, std::move(path), std::move(name)};
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->send_file(std::move(t), std::move(handler), std::move(progress)));
}
void client::interrupt_attachment(std::int64_t id, bool cancel, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->interrupt_attachment(id, cancel, std::move(handler)));
}
void client::pending_attachments(pending_attachments_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->restore_attachments(std::move(handler)));
}
void client::get_attachment(std::int64_t conversation,
                            std::int64_t message,
                            std::string path,
                            attachment_handler handler,
                            std::int64_t limit,
                            download_options options,
                            std::int64_t item)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->get_attachment(conversation, message, item, std::move(path), limit, std::move(handler), std::move(options)));
}

void client::get_forwarded_messages(std::int64_t conversation,
                                    std::int64_t message,
                                    std::int64_t after,
                                    std::function<void(std::expected<forwarded_page, error>)> handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<forwarded_page>("get_forwarded_messages",
                                            make_params("conversation", conversation, "message", message, "after", after),
                                            std::move(handler)));
}
void client::create_poll(std::int64_t room,
                         std::string question,
                         std::vector<std::string> options,
                         poll_settings settings,
                         std::int64_t id,
                         message_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_message(
        "send_message",
        make_params("conversation", room, "text", question, "poll_options", options, "poll_settings", settings, "client_id", id),
        std::move(handler)));
}
void client::get_poll(std::int64_t room, std::int64_t message, poll_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<poll_state>("get_poll", make_params("conversation", room, "message", message), std::move(handler)));
}
void client::vote_poll(std::int64_t room, std::int64_t message, std::int64_t choices, poll_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_page<poll_state>(
        "vote_poll", make_params("conversation", room, "message", message, "choices", choices), std::move(handler)));
}
void client::close_poll(std::int64_t room, std::int64_t message, poll_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<poll_state>("close_poll", make_params("conversation", room, "message", message), std::move(handler)));
}
void client::get_poll_voters(
    std::int64_t room, std::int64_t message, std::int64_t choice, std::int64_t after, std::function<void(std::expected<poll_voters, error>)> handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<poll_voters>("get_poll_voters",
                                         make_params("conversation", room, "message", message, "choice", choice, "after", after),
                                         std::move(handler)));
}
void client::forward_bundle(std::int64_t conversation, std::vector<std::int64_t> messages, std::int64_t client_id, message_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_message(
        "send_message", make_params("conversation", conversation, "bundle", messages, "client_id", client_id), std::move(handler)));
}
void client::forward_message(std::int64_t conversation, std::int64_t source, std::int64_t client_id, message_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_message(
        "send_message", make_params("conversation", conversation, "forward", source, "client_id", client_id), std::move(handler)));
}
void client::delete_message(std::int64_t conversation, std::int64_t message, message_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_message(
        "delete_message", make_params("conversation", conversation, "message", message), std::move(handler)));
}

void client::set_message_reaction(std::int64_t conversation, std::int64_t message, std::string emoji, reaction_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->set_message_reaction(conversation, message, std::move(emoji), std::move(handler)));
}

void client::edit_message(std::int64_t conversation, std::int64_t message, std::string text, message_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_message("edit_message",
                               make_params("conversation", conversation, "message", message, "text", std::move(text)),
                               std::move(handler)));
}

void client::search_users(std::string query, users_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->search_users(std::move(query), std::move(handler)));
}

void client::get_user_profile(std::int64_t user, profile_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_page<user_profile>("get_user_profile", make_params("user", user), std::move(handler)));
}
void client::set_user_profile(std::string nickname, std::string signature, group_action_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->group_action("set_user_profile", make_params("nickname", std::move(nickname), "signature", std::move(signature)), std::move(handler)));
}
void client::set_profile_changed_handler(profile_changed_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->profile_handler_ = std::move(handler);
}
void client::set_friendship_handler(connection_handler handler)
{
    std::lock_guard lock(impl_->handler_mutex_);
    impl_->friendship_handler_ = std::move(handler);
}

void client::get_friend_requests(friend_requests_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->get_friend_requests(std::move(handler)));
}

void client::send_friend_request(std::int64_t user, friendship_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->change_friendship("send_friend_request", make_params("user", user), std::move(handler)));
}

void client::respond_friend_request(std::int64_t user, bool accept, friendship_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->change_friendship("respond_friend_request", make_params("user", user, "accept", accept), std::move(handler)));
}

void client::cancel_friend_request(std::int64_t user, friendship_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->change_friendship("cancel_friend_request", make_params("user", user), std::move(handler)));
}

void client::remove_contact(std::int64_t user, remove_contact_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(
        impl_->request_bool("remove_contact", make_params("user", user), "removed", std::move(handler)));
}

void client::mark_read(std::int64_t user, std::int64_t message, mark_read_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->mark_read(user, message, std::move(handler)));
}

void client::set_typing(std::int64_t conversation, bool typing, typing_result_handler handler)
{
    boost::capy::run_async(impl_->io_context_.get_executor())(impl_->request_bool(
        "set_typing", make_params("conversation", conversation, "typing", typing), "realtime", std::move(handler)));
}

}
