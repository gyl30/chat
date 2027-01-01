#include <atomic>
#include <chrono>
#include <algorithm>
#include <cstdint>
#include <deque>
#include <expected>
#include <functional>
#include <future>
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
#include <boost/corosio/delay.hpp>
#include <boost/corosio/io_context.hpp>

#include <chat/client.hpp>
#include <chat/detail/base64.hpp>

#include "websocket.hpp"
#include "attachment_files.hpp"
#include "diagnostic_log.hpp"
#include "rpc_payload.hpp"
#include "rpc_channel.hpp"
#include "avatar_transfer.hpp"
#include "draft_sync.hpp"
#include "local_account.hpp"
#include "local_copy.hpp"
#include "text_outbox.hpp"
#include "attachment_transfer.hpp"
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
using detail::local_storage_error;
using detail::make_error;
using detail::read_fields;
using detail::read_member;
using detail::read_payload;
using detail::request_params;

using detail::response_handler;

}

struct client::impl final : detail::session_host
{
    enum class connection_state
    {
        kDisconnected,
        kConnecting,
        kConnected,
    };

    impl(client_events handlers, std::string directory)
        : events(std::move(handlers)),
          transfer_directory(std::move(directory)),
          websocket(io),
          work(boost::capy::make_work_guard(io.get_executor())),
          network_thread([this] { io.run(); })
    {
    }

    ~impl()
    {
        suppress_callbacks.store(true);

        std::promise<void> stopped;
        auto stopped_future = stopped.get_future();
        spawn(shutdown(&stopped));
        stopped_future.wait();

        attachments.close();
        work.reset();
        network_thread.join();
    }

    template <class T>
    static T read_params(dom::object fields)
    {
        T value{};
        read_fields(fields, value);
        return value;
    }

    template <class THandler, class... TArgs>
    void notify(THandler const& handler, TArgs&&... args)
    {
        if (handler && !suppress_callbacks.load())
        {
            handler(std::forward<TArgs>(args)...);
        }
    }

    template <class TFunction>
    static boost::capy::task<> invoke(TFunction function)
    {
        function();
        co_return;
    }

    template <class TFunction>
    void post(TFunction function)
    {
        spawn(invoke(std::move(function)));
    }

    template <class T>
    void call(std::string method, request_params params, result_handler<T> handler)
    {
        post([this, method = std::move(method), params = std::move(params), handler = std::move(handler)] mutable
             { request_page<T>(std::move(method), std::move(params), std::move(handler)); });
    }

    template <class T>
    void call(std::string method, request_params params, char const* field, result_handler<T> handler)
    {
        post([this, method = std::move(method), params = std::move(params), field, handler = std::move(handler)] mutable
             { request_field<T>(std::move(method), std::move(params), field, std::move(handler)); });
    }

    void call_message(std::string method, request_params params, result_handler<message> handler)
    {
        post([this, method = std::move(method), params = std::move(params), handler = std::move(handler)] mutable
             { request_message(std::move(method), std::move(params), std::move(handler)); });
    }

    void report_error(error const& value) override { notify(events.error_reported, value); }

    void fail_pending(error value)
    {
        auto pending = std::move(pending_requests);
        pending_requests.clear();
        for (auto& [id, handler] : pending)
        {
            if (suppress_callbacks.load())
            {
                return;
            }
            diagnostics::log("layer=sdk event=request_ended connection={} request_id={} kind={}", connection_id, id, static_cast<int>(value.kind));
            handler(std::unexpected(value));
        }
    }

    void send_request(std::string method, request_params params, response_handler handler) override
    {
        if (suppress_callbacks.load())
        {
            return;
        }
        if (connection != connection_state::kConnected || closing)
        {
            handler(std::unexpected(make_error(error_kind::kTransport, "Not connected")));
            return;
        }

        auto const id = next_request_id++;
        auto payload = encode_request(method, params, id);
        if (!payload)
        {
            handler(std::unexpected(payload.error()));
            return;
        }
        diagnostics::log(
            "layer=sdk event=request_enqueue connection={} request_id={} method={} bytes={}", connection_id, id, method, payload->size());
        pending_requests.emplace(id, std::move(handler));
        outgoing.push_back({id, std::move(*payload)});
        websocket.interrupt_receive();
    }

    void receive(std::string const& payload)
    {
        dom::object object;
        if (response_parser.parse(payload).get(object))
        {
            diagnostics::log("layer=sdk event=frame_rejected connection={} bytes={}", connection_id, payload.size());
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
                copy.forget();
                closing = true;
                outgoing.clear();
                websocket.cancel();
                stop_attachments();
            }
            notify(revoked ? events.login_revoked : events.login_sessions_changed);
            return;
        }

        copy.observe(method_name, fields);
        if (method_name == "message" || method_name == "message_updated")
        {
            auto notification = read_params<message>(fields);
            diagnostics::log("layer=sdk event=notification_decoded method={} connection={} user={} conversation={} sender={} message_id={} bytes={}",
                             method_name,
                             connection_id,
                             account,
                             notification.conversation,
                             notification.from,
                             notification.id,
                             notification.text.size());
            attachments.retire_published_attachment(notification);
            notify(method_name == "message_updated" ? events.message_updated : events.message_received, std::move(notification));
            return;
        }
        if (method_name == "draft_changed")
        {
            drafts.apply(read_params<conversation_draft>(fields));
            return;
        }
        if (method_name == "message_bookmark_changed")
        {
            notify(events.bookmark_changed, integer_field(fields, "message").value_or(0));
            return;
        }
        if (method_name == "poll_updated")
        {
            notify(events.poll_changed, read_params<poll_update>(fields));
            return;
        }
        if (method_name == "reaction")
        {
            notify(events.reaction_changed, read_params<reaction_update>(fields));
            return;
        }
        if (method_name == "read")
        {
            struct read_event
            {
                std::int64_t conversation = 0, user = 0, message = 0;
            };
            auto const event = read_params<read_event>(fields);
            notify(events.messages_read, event.conversation, event.user, event.message);
            return;
        }
        if (method_name == "typing")
        {
            notify(events.typing_changed, read_params<typing_event>(fields));
            return;
        }
        if (method_name == "presence")
        {
            notify(events.presence_changed, read_params<presence>(fields));
            return;
        }
        if (method_name == "contacts_changed" || method_name == "friendship")
        {
            notify(method_name == "friendship" ? events.friendship_changed : events.contacts_changed);
            return;
        }
        if (method_name == "blocks_changed")
        {
            notify(events.blocks_changed, read_params<block_update>(fields));
            return;
        }
        if (method_name == "profile_changed")
        {
            notify(events.profile_changed, integer_field(fields, "user").value_or(0));
            return;
        }
        if (method_name == "conversation_view")
        {
            notify(events.view_changed, read_params<conversation_view_event>(fields));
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
            if (event.removed)
            {
                outbox.conversation_unavailable(event.conversation);
            }
            notify(events.conversation_changed, event.conversation, event.removed);
            return;
        }
        if (method_name == "join_request")
        {
            notify(events.join_request_changed, read_params<group_join_request_event>(fields));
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
            notify(events.avatar_changed, event.user, event.avatar);
            return;
        }
        report_error(make_error(error_kind::kProtocol, "Invalid JSON-RPC notification"));
    }

    void receive_response(dom::object object, dom::element const& id_value)
    {
        auto const id = read_payload<std::int64_t>(id_value).value_or(0);
        auto pending = pending_requests.find(id);
        if (pending == pending_requests.end())
        {
            return;
        }

        auto handler = std::move(pending->second);
        pending_requests.erase(pending);
        if (suppress_callbacks.load())
        {
            return;
        }

        if (auto result = find_field(object, "result"))
        {
            diagnostics::log("layer=sdk event=response_parse connection={} request_id={} result=ok", connection_id, id);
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
        diagnostics::log("layer=sdk event=response_parse connection={} request_id={} result=rpc_error code={}", connection_id, id, failure.code);
        handler(std::unexpected(make_error(error_kind::kRpc, std::move(failure.message), static_cast<int>(failure.code))));
    }

    boost::capy::task<> open(std::string url)
    {
        if (connection != connection_state::kDisconnected)
        {
            report_error(make_error(error_kind::kTransport, "Connection already open"));
            co_return;
        }

        use_endpoint(std::move(url));
        attachments.reopen();
        connection = connection_state::kConnecting;
        closing = false;

        auto [connect_ec] = co_await websocket.connect(endpoint);
        if (connect_ec)
        {
            websocket.close();
            connection = connection_state::kDisconnected;
            if (!closing)
            {
                report_error(make_error(error_kind::kTransport,
                                        connect_ec == std::errc::resource_unavailable_try_again ? std::string("Server busy") : connect_ec.message()));
            }
            closing = false;
            co_return;
        }

        if (closing)
        {
            websocket.close();
            connection = connection_state::kDisconnected;
            closing = false;
            co_return;
        }

        connection = connection_state::kConnected;
        ++connection_id;
        diagnostics::log("layer=sdk event=connection_open connection={}", connection_id);
        notify(events.connected);

        std::optional<std::error_code> connection_error;
        for (;;)
        {
            while (!outgoing.empty() && !closing)
            {
                auto message = std::move(outgoing.front());
                outgoing.pop_front();
                auto [send_ec] = co_await websocket.send_text(message.payload);
                diagnostics::log("layer=sdk event=request_write connection={} request_id={} code={}", connection_id, message.id, send_ec.value());
                if (send_ec)
                {
                    connection_error = send_ec;
                    break;
                }
            }

            if (closing || connection_error)
            {
                break;
            }

            auto receive_result = co_await websocket.receive();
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

        if (connection_error && !closing)
        {
            while (!closing && !suppress_callbacks.load())
            {
                auto message = websocket.take_pending_message();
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
                         connection_id,
                         pending_requests.size(),
                         connection_error.value_or(std::error_code{}).value());
        websocket.close();
        outgoing.clear();
        connection = connection_state::kDisconnected;
        stop_attachments();
        fail_pending(make_error(error_kind::kTransport, "Connection closed"));
        outbox.clear_deferred();

        if (connection_error && !closing)
        {
            report_error(make_error(error_kind::kTransport, connection_error->message()));
        }
        closing = false;
        notify(events.disconnected);
    }

    void use_endpoint(std::string url)
    {
        if (endpoint != url)
        {
            leave_account();
            clear_login();
        }
        endpoint = std::move(url);
    }

    void leave_account()
    {
        outbox.set_local_user(0);
        drafts.set_local_user(0);
        copy.forget();
    }

    boost::capy::task<> close(bool keep_local_account)
    {
        if (!keep_local_account)
        {
            leave_account();
        }
        if (connection != connection_state::kDisconnected)
        {
            closing = true;
            websocket.cancel();
        }
        co_return;
    }

    boost::capy::task<> shutdown(std::promise<void>* stopped)
    {
        closing = true;
        websocket.cancel();
        stop_attachments();
        stopped->set_value();
        co_return;
    }

    void clear_login()
    {
        login_username.clear();
        login_token.clear();
        login_user = 0;
    }

    void forget_login()
    {
        if (journal.is_open() && !login_token.empty())
        {
            if (auto error = journal.exec("DELETE FROM login_credentials WHERE username=? AND token=?", login_username, login_token); error)
            {
                report_error(local_storage_error("无法清理本地登录凭证"));
            }
        }
        copy.erase(login_user);
        clear_login();
    }

    std::expected<std::optional<std::string>, error> open_journal()
    {
        journal = {};
        auto db = detail::open_transfer_journal(transfer_directory, endpoint);
        if (!db && db.error().kind == error_kind::kLocalStorage)
        {
            return std::unexpected(std::move(db.error()));
        }
        std::optional<std::string> secret;
        if (db)
        {
            if (auto stored = detail::installation_secret(*db))
            {
                secret = std::move(*stored);
                journal = std::move(*db);
            }
        }
        copy.open(journal);
        return secret;
    }

    std::int64_t load_login(std::string const& username)
    {
        auto saved = detail::find_login(journal, username);
        if (!saved)
        {
            return 0;
        }
        login_username = username;
        login_token = std::move(saved->token);
        login_user = saved->user;
        return login_user;
    }

    boost::capy::task<> open_saved_login(std::string url, std::string username, result_handler<std::int64_t> handler)
    {
        if (connection != connection_state::kDisconnected)
        {
            handler(0);
            co_return;
        }
        use_endpoint(std::move(url));
        if (auto opened = open_journal(); !opened)
        {
            handler(std::unexpected(std::move(opened.error())));
            co_return;
        }
        auto const user = load_login(username);
        if (user > 0)
        {
            local_username = std::move(username);
            outbox.set_local_user(user);
            drafts.set_local_user(user);
        }
        handler(user);
        if (user > 0)
        {
            copy.show(user);
        }
    }

    boost::capy::task<> authenticate(std::string username,
                                     std::optional<std::string> password,
                                     std::string device_name,
                                     std::string client_type,
                                     result_handler<authentication_result> handler)
    {
        request_params params;
        if (!account)
        {
            if (username != local_username)
            {
                leave_account();
            }
            auto secret = open_journal();
            if (!secret)
            {
                handler(std::unexpected(std::move(secret.error())));
                co_return;
            }
            if (*secret)
            {
                params.add("device_secret", **secret);
            }
        }
        auto const resuming = !password;
        if (resuming)
        {
            if (login_username != username || login_token.empty())
            {
                load_login(username);
            }
            if (login_username != username || login_token.empty())
            {
                handler(std::unexpected(make_error(error_kind::kRpc, "No saved login session", std::to_underlying(rpc_error::kLoginSessionInvalid))));
                co_return;
            }
            params.add("token", login_token);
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
                             if (resuming && response.error().is(rpc_error::kLoginSessionInvalid))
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
                                 read_member(find_field(*response, "token"), login_token);
                                 login_username = username;
                             }
                             if (detail::save_login(journal, login_username, {login_token, value.user}))
                             {
                                 report_error(local_storage_error("无法保存登录凭证，仅在本次运行中保留"));
                             }
                             account = login_user = value.user;
                             outbox.set_local_user(value.user);
                             drafts.set_local_user(value.user);
                             local_username = std::move(username);
                         }
                         handler(value);
                         if (value.authenticated)
                         {
                             copy.start();
                             outbox.flush();
                             drafts.synchronize();
                         }
                     });
        co_return;
    }

    boost::capy::task<> logout_session(result_handler<bool> handler)
    {
        send_request("logout_session",
                     {},
                     [this, handler = std::move(handler)](auto reply) mutable
                     {
                         forget_login();
                         copy.forget();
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

    boost::capy::task<> delete_account(std::string password, result_handler<void> handler)
    {
        send_request("delete_account",
                     make_params("password", std::move(password)),
                     [this, handler = std::move(handler)](auto reply) mutable
                     {
                         if (!reply)
                         {
                             handler(std::unexpected(std::move(reply.error())));
                             return;
                         }
                         auto const user = account;
                         stop_attachments();
                         forget_login();
                         leave_account();
                         local_username.clear();
                         if (auto error = detail::erase_local_account(journal, user); error)
                         {
                             report_error(local_storage_error("无法清理本机账号数据"));
                         }
                         handler({});
                     });
        co_return;
    }

    template <class TPage, class THandler>
    void request_page(std::string method, request_params params, THandler handler)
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
    }

    template <class TValue, class THandler>
    void request_field(std::string method, request_params params, char const* key, THandler handler)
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
    }

    boost::capy::task<> get_messages(history_query query, result_handler<messages_result> handler)
    {
        request_params params;
        params.add("conversation", query.conversation);
        auto add = [&params](char const* key, std::optional<std::int64_t> value)
        {
            if (value)
            {
                params.add(key, *value);
            }
        };
        add("before", query.before);
        add("after", query.after);
        add("around", query.around);
        add("thread", query.thread);
        if (query.query)
        {
            params.add("query", *query.query);
        }
        if (query.category)
        {
            params.add("category", category_name(*query.category));
        }
        add("limit", query.limit);
        if (query.capture_unread)
        {
            params.add("capture_unread", true);
        }
        send_request(query.query && !query.category ? "search_messages" : "get_messages",
                     std::move(params),
                     [this, query, handler = std::move(handler)](auto response) mutable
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
                             attachments.retire_published_attachment(item);
                         }
                         diagnostics::log(
                             "layer=sdk event=history_decoded connection={} user={} conversation={} before={} after={} around={} category={} rows={}",
                             connection_id,
                             account,
                             query.conversation,
                             query.before.value_or(0),
                             query.after.value_or(0),
                             query.around.value_or(0),
                             query.category ? category_name(*query.category) : "",
                             page.messages.size());
                         handler(std::move(page));
                     });

        co_return;
    }

    struct upload_job
    {
        pending_attachment task;
        detail::inspected_file file;
        std::stop_source stop;
        bool putting = false;
        result_handler<message> handler;
        std::function<void(std::int64_t, std::int64_t)> progress;
    };
    using job_ptr = std::shared_ptr<upload_job>;
    void stop_attachments()
    {
        account = 0;
        attachments.stop();
        copy.stop();
    }

    void request_message(std::string method, request_params params, result_handler<message> handler)
    {
        send_request(std::move(method),
                     std::move(params),
                     [this, handler = std::move(handler)](auto result) mutable
                     {
                         if (!result)
                         {
                             handler(std::unexpected(std::move(result.error())));
                             return;
                         }
                         handler(accept_message(*result));
                     });
    }

    sqlite_database& database() override { return journal; }
    std::int64_t remote_user() const override { return account; }
    std::uint64_t connection_serial() const override { return connection_id; }
    bool can_send() const override { return connection == connection_state::kConnected && !closing && !suppress_callbacks.load(); }
    bool shutting_down() const override { return suppress_callbacks.load(); }
    std::int64_t pending_request_id() const override { return can_send() ? static_cast<std::int64_t>(next_request_id) : 0; }
    void spawn(boost::capy::task<> task) override { boost::capy::run_async(io.get_executor())(std::move(task)); }
    void search_scopes(result_handler<std::vector<message_search_scope>> handler) override
    {
        request_page<std::vector<message_search_scope>>("message_search_scopes", {}, std::move(handler));
    }
    void publish_outbox(pending_text item) override { notify(events.outbox_changed, std::move(item)); }
    void publish_draft(compose_draft value) override { notify(events.draft_changed, std::move(value)); }
    void deliver_message(message value) override { notify(events.message_received, std::move(value)); }
    message accept_message(dom::element response) override { return copy.accept(response); }
    void publish_conversations(std::expected<conversation_update, error> update) override { notify(events.conversations_changed, std::move(update)); }
    void run_after(std::chrono::milliseconds delay, std::stop_token stop, std::function<void()> action) override
    {
        boost::capy::run_async(io.get_executor(), std::move(stop))(delayed(delay, std::move(action)));
    }
    static boost::capy::task<> delayed(std::chrono::milliseconds delay, std::function<void()> action)
    {
        auto [ec] = co_await boost::corosio::delay(delay);
        if (!ec)
        {
            action();
        }
    }

    template <class T, class TObserve>
    void call_observed(std::string method, request_params params, TObserve observe, result_handler<T> handler)
    {
        post(
            [this, method = std::move(method), params = std::move(params), observe = std::move(observe), handler = std::move(handler)] mutable
            {
                send_request(std::move(method),
                             std::move(params),
                             [observe = std::move(observe), handler = std::move(handler)](auto response)
                             {
                                 if (!response)
                                 {
                                     handler(std::unexpected(std::move(response.error())));
                                     return;
                                 }
                                 observe(*response);
                                 handler(read_payload<T>(*response).value_or(T{}));
                             });
            });
    }

    result_handler<messages_result> retiring(result_handler<messages_result> handler)
    {
        return [this, handler = std::move(handler)](std::expected<messages_result, error> page)
        {
            if (page)
            {
                for (auto const& item : page->messages)
                {
                    attachments.retire_published_attachment(item);
                }
            }
            handler(std::move(page));
        };
    }

    client_events events;
    std::string transfer_directory, endpoint;
    sqlite_database journal;
    std::string login_username, login_token, local_username;
    std::int64_t login_user = 0;
    std::int64_t account = 0;
    boost::corosio::io_context io{1};
    detail::websocket_client websocket;
    boost::capy::work_guard<boost::corosio::io_context::executor_type> work;
    std::thread network_thread;
    detail::draft_sync drafts{*this};
    detail::text_outbox outbox{*this, drafts};
    detail::avatar_transfer avatars{*this};
    detail::attachment_transfer attachments{*this};
    detail::local_copy copy{*this};

    std::int64_t next_request_id = 1;
    dom::parser response_parser;
    std::unordered_map<std::int64_t, response_handler> pending_requests;
    struct outgoing_request
    {
        std::int64_t id;
        std::string payload;
    };
    std::deque<outgoing_request> outgoing;
    std::uint64_t connection_id = 0;
    connection_state connection = connection_state::kDisconnected;
    bool closing = false;

    std::atomic_bool suppress_callbacks = false;
};

client::client(client_events events, std::string directory) : impl_(std::make_unique<impl>(std::move(events), std::move(directory))) {}

client::~client()
{
    if (impl_->network_thread.get_id() == std::this_thread::get_id())
    {
        impl_->suppress_callbacks.store(true);
        std::thread([state = std::move(impl_)] mutable { state.reset(); }).detach();
    }
}

std::int64_t client::new_client_id()
{
    static std::mutex mutex;
    static std::mt19937_64 engine{std::random_device{}()};
    std::lock_guard lock(mutex);
    return static_cast<std::int64_t>((engine() >> 1U) | 1ULL);
}

void client::connect(std::string url) { impl_->spawn(impl_->open(std::move(url))); }

void client::close(bool keep_local_account) { impl_->spawn(impl_->close(keep_local_account)); }

void client::authenticate(
    std::string username, std::string password, std::string device_name, std::string client_type, result_handler<authentication_result> handler)
{
    impl_->spawn(impl_->authenticate(std::move(username), std::move(password), std::move(device_name), std::move(client_type), std::move(handler)));
}

void client::resume_session(std::string username, result_handler<authentication_result> handler)
{
    impl_->spawn(impl_->authenticate(std::move(username), {}, {}, {}, std::move(handler)));
}

void client::open_saved_login(std::string url, std::string username, result_handler<std::int64_t> handler)
{
    impl_->spawn(impl_->open_saved_login(std::move(url), std::move(username), std::move(handler)));
}

void client::register_user(std::string username, std::string password, result_handler<std::int64_t> handler)
{
    impl_->call("register", make_params("username", std::move(username), "password", std::move(password)), "user", std::move(handler));
}

void client::get_login_sessions(result_handler<std::vector<login_session>> handler)
{
    impl_->call<login_session_list>("list_login_sessions",
                                    {},
                                    [handler = std::move(handler)](std::expected<login_session_list, error> result)
                                    { handler(std::move(result).transform([](login_session_list list) { return std::move(list.sessions); })); });
}

void client::revoke_login_session(std::int64_t session, result_handler<bool> handler)
{
    impl_->call("revoke_login_session", make_params("session", session), "changed", std::move(handler));
}

void client::revoke_other_login_sessions(result_handler<bool> handler)
{
    impl_->call("revoke_other_login_sessions", {}, "changed", std::move(handler));
}

void client::logout_session(result_handler<bool> handler) { impl_->spawn(impl_->logout_session(std::move(handler))); }

void client::delete_account(std::string password, result_handler<void> handler)
{
    impl_->spawn(impl_->delete_account(std::move(password), std::move(handler)));
}

void client::change_password(std::string current, std::string replacement, result_handler<bool> handler)
{
    impl_->call("change_password",
                make_params("current_password", std::move(current), "new_password", std::move(replacement)),
                "changed",
                std::move(handler));
}

void client::sync_conversations()
{
    impl_->post([this] { impl_->copy.request_sync(); });
}

void client::open_direct_conversation(std::int64_t user, result_handler<std::int64_t> handler)
{
    impl_->call("open_direct_conversation", make_params("user", user), "conversation", std::move(handler));
}

void client::set_notification_level(std::int64_t conversation, notification_level level, std::int64_t until, result_handler<bool> handler)
{
    impl_->call("set_notification_level",
                make_params("conversation", conversation, "level", static_cast<int>(level), "until", until),
                "changed",
                std::move(handler));
}

void client::mark_conversations_read(std::optional<std::int64_t> conversation, std::optional<std::int64_t> folder, result_handler<bool> handler)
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
    impl_->call("mark_conversations_read", std::move(params), "changed", std::move(handler));
}

void client::mark_read(std::int64_t conversation, std::int64_t message, result_handler<std::int64_t> handler)
{
    impl_->call<std::int64_t>("mark_read",
                              make_params("conversation", conversation, "message", message),
                              "message",
                              [this, conversation, handler = std::move(handler)](auto read)
                              {
                                  if (read)
                                  {
                                      impl_->copy.set_read(conversation, impl_->account, *read);
                                  }
                                  handler(std::move(read));
                              });
}

void client::set_unread_mark(std::int64_t conversation, bool marked, result_handler<bool> handler)
{
    impl_->call("set_unread_mark", make_params("conversation", conversation, "marked", marked), "changed", std::move(handler));
}

void client::set_conversation_pinned(std::int64_t conversation, bool pinned, result_handler<bool> handler)
{
    impl_->call("set_conversation_pinned", make_params("conversation", conversation, "pinned", pinned), "pinned", std::move(handler));
}

void client::clear_history(std::int64_t conversation, std::int64_t through, result_handler<std::int64_t> handler)
{
    impl_->call<std::int64_t>("clear_history",
                              make_params("conversation", conversation, "through", through),
                              "through",
                              [this, conversation, handler = std::move(handler)](auto cleared)
                              {
                                  if (cleared)
                                  {
                                      impl_->copy.clear_history(conversation, *cleared);
                                  }
                                  handler(std::move(cleared));
                              });
}

void client::hide_conversation(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("hide_conversation", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::create_conversation_folder(std::string name, result_handler<bool> handler)
{
    impl_->call("create_conversation_folder", make_params("name", std::move(name)), "changed", std::move(handler));
}

void client::rename_conversation_folder(std::int64_t folder, std::string name, result_handler<bool> handler)
{
    impl_->call("rename_conversation_folder", make_params("folder", folder, "name", std::move(name)), "changed", std::move(handler));
}

void client::delete_conversation_folder(std::int64_t folder, result_handler<bool> handler)
{
    impl_->call("delete_conversation_folder", make_params("folder", folder), "changed", std::move(handler));
}

void client::reorder_conversation_folder(std::int64_t folder, bool up, result_handler<bool> handler)
{
    impl_->call("reorder_conversation_folder", make_params("folder", folder, "up", up), "changed", std::move(handler));
}

void client::move_conversation_to_folder(std::int64_t conversation, std::int64_t folder, result_handler<bool> handler)
{
    impl_->call("move_conversation_to_folder", make_params("conversation", conversation, "folder", folder), "changed", std::move(handler));
}

void client::set_typing(std::int64_t conversation, bool typing, result_handler<bool> handler)
{
    impl_->call("set_typing", make_params("conversation", conversation, "typing", typing), "realtime", std::move(handler));
}

void client::create_channel(std::string title, result_handler<std::int64_t> handler)
{
    impl_->call("create_channel", make_params("title", std::move(title)), "conversation", std::move(handler));
}

void client::agent_inbox(result_handler<std::vector<agent_entry>> handler)
{
    impl_->call("agent_inbox", {}, "entries", std::move(handler));
}

void client::list_bots(result_handler<std::vector<bot_info>> handler)
{
    impl_->call("list_bots", {}, "bots", std::move(handler));
}

void client::create_bot(std::string name, std::string description, bool receive, bool upload, result_handler<bot_credentials> handler)
{
    auto params = make_params("name", std::move(name), "description", std::move(description), "can_receive", receive, "can_upload", upload);
    impl_->call("create_bot", std::move(params), std::move(handler));
}

void client::update_bot(bot_info bot, result_handler<bool> handler)
{
    auto params = make_params("bot_id", bot.id, "name", bot.name, "description", bot.description,
                              "can_receive", bot.can_receive, "can_upload", bot.can_upload);
    impl_->call("update_bot", std::move(params), "changed", std::move(handler));
}

void client::delete_bot(std::int64_t bot, result_handler<bool> handler)
{
    impl_->call("delete_bot", make_params("bot_id", bot), "changed", std::move(handler));
}

void client::list_bot_bindings(std::int64_t bot, result_handler<bot_bindings> handler)
{
    impl_->call("list_bot_bindings", make_params("bot_id", bot), std::move(handler));
}

void client::set_bot_binding(std::int64_t bot, bot_binding binding, result_handler<bool> handler)
{
    auto params = make_params("bot_id", bot, "conversation", binding.conversation, "alias", binding.alias,
                              "can_receive", binding.can_receive, "can_send", binding.can_send, "can_upload", binding.can_upload);
    impl_->call("set_bot_binding", std::move(params), "changed", std::move(handler));
}

void client::remove_bot_binding(std::int64_t bot, std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("remove_bot_binding", make_params("bot_id", bot, "conversation", conversation), "changed", std::move(handler));
}

void client::set_bot_avatar(std::int64_t bot, std::string data, result_handler<avatar_state> handler)
{
    impl_->post([this, bot, data = std::move(data), handler = std::move(handler)] mutable
    {
        if (!impl_->suppress_callbacks.load())
            impl_->avatars.upload(std::move(data), 0, std::move(handler), bot);
    });
}

void client::clear_bot_avatar(std::int64_t bot, result_handler<avatar_state> handler)
{
    impl_->post([this, bot, handler = std::move(handler)] mutable { impl_->avatars.clear(0, std::move(handler), bot); });
}

void client::rotate_bot_token(std::int64_t bot, result_handler<bot_credentials> handler)
{
    impl_->call("rotate_bot_token", make_params("bot_id", bot), std::move(handler));
}

void client::revoke_bot_token(std::int64_t bot, result_handler<bool> handler)
{
    impl_->call("revoke_bot_token", make_params("bot_id", bot), "changed", std::move(handler));
}

void client::list_publish_keys(std::int64_t conversation, result_handler<publish_keys> handler)
{
    impl_->call("list_publish_keys", make_params("conversation", conversation), std::move(handler));
}

void client::create_publish_key(std::int64_t conversation, std::string name, result_handler<std::string> handler)
{
    impl_->call("create_publish_key", make_params("conversation", conversation, "name", std::move(name)), "token", std::move(handler));
}

void client::revoke_publish_key(std::int64_t conversation, std::int64_t key, result_handler<bool> handler)
{
    impl_->call("revoke_publish_key", make_params("conversation", conversation, "key_id", key), "changed", std::move(handler));
}

void client::list_channels(std::string query, std::optional<std::int64_t> before, result_handler<channels_result> handler)
{
    auto params = make_params("query", std::move(query));
    if (before)
    {
        params.add("before", *before);
    }
    impl_->call("list_channels", std::move(params), std::move(handler));
}

void client::subscribe_channel(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("subscribe_channel", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::unsubscribe_channel(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("unsubscribe_channel", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::delete_channel(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("delete_channel", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::create_group(std::string title, std::vector<std::int64_t> members, result_handler<std::int64_t> handler)
{
    impl_->call("create_group", make_params("title", std::move(title), "members", std::move(members)), "conversation", std::move(handler));
}

void client::get_members(std::int64_t conversation, result_handler<std::vector<conversation_member>> handler)
{
    impl_->call("get_members", make_params("conversation", conversation), "members", std::move(handler));
}

void client::set_group_admin(std::int64_t conversation, std::int64_t user, bool admin, result_handler<bool> handler)
{
    impl_->call("set_group_admin", make_params("conversation", conversation, "user", user, "admin", admin), "changed", std::move(handler));
}

void client::transfer_group_owner(std::int64_t conversation, std::int64_t user, result_handler<bool> handler)
{
    impl_->call("transfer_group_owner", make_params("conversation", conversation, "user", user), "changed", std::move(handler));
}

void client::set_group_mute(std::int64_t conversation, bool muted, result_handler<bool> handler)
{
    impl_->call("set_group_mute", make_params("conversation", conversation, "muted", muted), "changed", std::move(handler));
}

void client::set_group_member_mute(std::int64_t conversation, std::int64_t user, std::int64_t seconds, result_handler<bool> handler)
{
    impl_->call("set_group_member_mute", make_params("conversation", conversation, "user", user, "seconds", seconds), "changed", std::move(handler));
}

void client::dissolve_group(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("dissolve_group", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::remove_group_member(std::int64_t conversation, std::int64_t user, result_handler<bool> handler)
{
    impl_->call("remove_group_member", make_params("conversation", conversation, "user", user), "changed", std::move(handler));
}

void client::rename_group(std::int64_t conversation, std::string title, result_handler<bool> handler)
{
    impl_->call("rename_group", make_params("conversation", conversation, "title", std::move(title)), "changed", std::move(handler));
}

void client::set_group_description(std::int64_t conversation, std::string text, result_handler<bool> handler)
{
    impl_->call("set_group_description", make_params("conversation", conversation, "text", std::move(text)), "changed", std::move(handler));
}

void client::set_group_announcement(std::int64_t conversation, std::string text, result_handler<bool> handler)
{
    impl_->call("set_group_announcement", make_params("conversation", conversation, "text", std::move(text)), "changed", std::move(handler));
}

void client::manage_group(group_management request, result_handler<group_governance> handler)
{
    impl_->call("group_governance",
                make_params("conversation", request.conversation, "action", std::move(request.action), "user", request.user, "token",
                            std::move(request.token), "seconds", request.seconds, "max_uses", request.max_uses, "before", request.before),
                std::move(handler));
}

void client::get_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler)
{
    impl_->call("get_group_invite", make_params("conversation", conversation), "token", std::move(handler));
}

void client::create_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler)
{
    impl_->call("create_group_invite", make_params("conversation", conversation), "token", std::move(handler));
}

void client::revoke_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler)
{
    impl_->call("revoke_group_invite", make_params("conversation", conversation), "token", std::move(handler));
}

void client::join_group(std::string token, result_handler<group_join_result> handler)
{
    impl_->call("join_group", make_params("token", std::move(token)), std::move(handler));
}

void client::set_group_join_approval(std::int64_t conversation, bool required, result_handler<bool> handler)
{
    impl_->call("set_group_join_approval", make_params("conversation", conversation, "required", required), "changed", std::move(handler));
}

void client::get_group_join_requests(std::int64_t conversation,
                                     std::optional<std::int64_t> before,
                                     result_handler<group_join_requests_result> handler)
{
    auto params = make_params("conversation", conversation);
    if (before)
    {
        params.add("before", *before);
    }
    impl_->call("get_group_join_requests", std::move(params), std::move(handler));
}

void client::respond_group_join_request(std::int64_t conversation, std::int64_t user, bool accept, result_handler<bool> handler)
{
    impl_->call(
        "respond_group_join_request", make_params("conversation", conversation, "user", user, "accept", accept), "changed", std::move(handler));
}

void client::invite_group_members(std::int64_t conversation, std::vector<std::int64_t> members, result_handler<bool> handler)
{
    impl_->call("invite_group_members", make_params("conversation", conversation, "members", std::move(members)), "changed", std::move(handler));
}

void client::leave_group(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("leave_group", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::pin_group_message(std::int64_t conversation, std::int64_t message, result_handler<bool> handler)
{
    impl_->call("pin_group_message", make_params("conversation", conversation, "message", message), "changed", std::move(handler));
}

void client::unpin_group_message(std::int64_t conversation, result_handler<bool> handler)
{
    impl_->call("unpin_group_message", make_params("conversation", conversation), "changed", std::move(handler));
}

void client::get_contacts(result_handler<contact_book> handler) { impl_->call("get_contacts", {}, std::move(handler)); }

void client::get_presence(result_handler<std::vector<presence>> handler) { impl_->call("get_presence", {}, "users", std::move(handler)); }

void client::search_users(std::string query, result_handler<std::vector<user>> handler)
{
    impl_->call("search_users", make_params("query", std::move(query)), "users", std::move(handler));
}

void client::get_user_profile(std::int64_t user, result_handler<user_profile> handler)
{
    impl_->call("get_user_profile", make_params("user", user), std::move(handler));
}

void client::set_user_profile(std::string nickname, std::string signature, result_handler<bool> handler)
{
    impl_->call("set_user_profile", make_params("nickname", std::move(nickname), "signature", std::move(signature)), "changed", std::move(handler));
}

void client::set_friend_remark(std::int64_t user, std::string remark, result_handler<bool> handler)
{
    impl_->call("set_friend_remark", make_params("user", user, "remark", std::move(remark)), "changed", std::move(handler));
}

void client::move_friend(std::int64_t user, std::string group, result_handler<bool> handler)
{
    impl_->call("move_friend", make_params("user", user, "group", std::move(group)), "changed", std::move(handler));
}

void client::create_friend_group(std::string name, result_handler<bool> handler)
{
    impl_->call("create_friend_group", make_params("name", std::move(name)), "changed", std::move(handler));
}

void client::rename_friend_group(std::string group, std::string name, result_handler<bool> handler)
{
    impl_->call("rename_friend_group", make_params("group", std::move(group), "name", std::move(name)), "changed", std::move(handler));
}

void client::delete_friend_group(std::string group, result_handler<bool> handler)
{
    impl_->call("delete_friend_group", make_params("group", std::move(group)), "changed", std::move(handler));
}

void client::get_friend_requests(result_handler<friend_requests_result> handler) { impl_->call("get_friend_requests", {}, std::move(handler)); }

void client::send_friend_request(std::int64_t user, result_handler<friendship_result> handler)
{
    impl_->call("send_friend_request", make_params("user", user), std::move(handler));
}

void client::respond_friend_request(std::int64_t user, bool accept, result_handler<friendship_result> handler)
{
    impl_->call("respond_friend_request", make_params("user", user, "accept", accept), std::move(handler));
}

void client::remove_contact(std::int64_t user, result_handler<bool> handler)
{
    impl_->call("remove_contact", make_params("user", user), "removed", std::move(handler));
}

void client::block_user(std::int64_t user, result_handler<bool> handler)
{
    impl_->call("block_user", make_params("user", user), "changed", std::move(handler));
}

void client::unblock_user(std::int64_t user, result_handler<bool> handler)
{
    impl_->call("unblock_user", make_params("user", user), "changed", std::move(handler));
}

void client::list_blocked_users(result_handler<std::vector<user>> handler) { impl_->call("list_blocked_users", {}, "users", std::move(handler)); }

void client::get_messages(history_query query, result_handler<messages_result> handler)
{
    impl_->spawn(impl_->get_messages(std::move(query), std::move(handler)));
}

void client::open_messages(history_position position, result_handler<messages_result> handler)
{
    impl_->post([this, position, handler = impl_->retiring(std::move(handler))] { impl_->copy.messages().open(position, handler); });
}

void client::refresh_messages(std::int64_t conversation, std::int64_t after, result_handler<messages_result> handler)
{
    impl_->post([this, conversation, after, handler = impl_->retiring(std::move(handler))]
                { impl_->copy.messages().refresh(conversation, after, handler); });
}

void client::get_older_messages(std::int64_t conversation, std::int64_t before, result_handler<messages_result> handler)
{
    impl_->post([this, conversation, before, handler = impl_->retiring(std::move(handler))]
                { impl_->copy.messages().older(conversation, before, handler); });
}

void client::search_all_messages(message_search_filter const& filter, std::optional<std::int64_t> before, result_handler<message_search_page> handler)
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
    add("before", before);
    impl_->call("search_all_messages", std::move(params), std::move(handler));
}

void client::get_message_search_scopes(result_handler<std::vector<message_search_scope>> handler)
{
    impl_->call("message_search_scopes", {}, std::move(handler));
}

void client::set_message_bookmark(std::int64_t message, bool bookmarked, result_handler<bookmark_state> handler)
{
    impl_->call("set_message_bookmark", make_params("message", message, "bookmarked", bookmarked), std::move(handler));
}

void client::get_message_bookmark(std::int64_t message, result_handler<bookmark_state> handler)
{
    impl_->call("get_message_bookmark", make_params("message", message), std::move(handler));
}

void client::list_message_bookmarks(std::string query, std::optional<std::int64_t> before, result_handler<bookmark_page> handler)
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
    impl_->call("list_message_bookmarks", std::move(params), std::move(handler));
}

void client::send_message(outgoing_text text, result_handler<void> handler)
{
    pending_text item{
        .client_id = text.client_id ? text.client_id : new_client_id(),
        .conversation = text.conversation,
        .reply_to = text.reply_to,
        .created = 0,
        .text = std::move(text.text),
        .options = text.options,
    };
    impl_->post([this, item = std::move(item), revision = text.draft_revision, handler = std::move(handler)] mutable
                { impl_->outbox.queue(std::move(item), revision, std::move(handler)); });
}

void client::get_pending_texts(result_handler<std::vector<pending_text>> handler)
{
    impl_->post([this, handler = std::move(handler)] mutable { impl_->outbox.list(std::move(handler)); });
}

void client::retry_text(std::int64_t client_id, result_handler<void> handler)
{
    impl_->post([this, client_id, handler = std::move(handler)] mutable { impl_->outbox.change(client_id, false, std::move(handler)); });
}

void client::discard_text(std::int64_t client_id, result_handler<void> handler)
{
    impl_->post([this, client_id, handler = std::move(handler)] mutable { impl_->outbox.change(client_id, true, std::move(handler)); });
}

void client::save_draft(std::int64_t user, compose_draft draft, result_handler<void> handler)
{
    impl_->post([this, user, draft = std::move(draft), handler = std::move(handler)] mutable
                { impl_->drafts.save(user, std::move(draft), std::move(handler)); });
}

void client::load_drafts(std::int64_t user, result_handler<std::vector<compose_draft>> handler)
{
    impl_->post([this, user, handler = std::move(handler)] mutable { impl_->drafts.load(user, std::move(handler)); });
}

void client::edit_message(std::int64_t conversation, std::int64_t message_id, std::string text, result_handler<message> handler)
{
    impl_->call_message(
        "edit_message", make_params("conversation", conversation, "message", message_id, "text", std::move(text)), std::move(handler));
}

void client::delete_message(std::int64_t conversation, std::int64_t message_id, result_handler<message> handler)
{
    impl_->call_message("delete_message", make_params("conversation", conversation, "message", message_id), std::move(handler));
}

void client::forward_message(std::int64_t conversation, std::int64_t source, std::int64_t client_id, result_handler<message> handler)
{
    impl_->call_message("send_message", make_params("conversation", conversation, "forward", source, "client_id", client_id), std::move(handler));
}

void client::forward_bundle(std::int64_t conversation, std::vector<std::int64_t> messages, std::int64_t client_id, result_handler<message> handler)
{
    impl_->call_message("send_message", make_params("conversation", conversation, "bundle", messages, "client_id", client_id), std::move(handler));
}

void client::get_forwarded_messages(std::int64_t conversation, std::int64_t message, std::int64_t after, result_handler<forwarded_page> handler)
{
    impl_->call("get_forwarded_messages", make_params("conversation", conversation, "message", message, "after", after), std::move(handler));
}

void client::set_message_reaction(std::int64_t conversation, std::int64_t message, std::string emoji, result_handler<reaction_update> handler)
{
    impl_->call_observed<reaction_update>(
        "set_message_reaction",
        make_params("conversation", conversation, "message", message, "emoji", std::move(emoji)),
        [this](auto reply) { impl_->copy.set_reactions(reply); },
        std::move(handler));
}

void client::create_poll(std::int64_t conversation,
                         std::string question,
                         std::vector<std::string> options,
                         poll_settings settings,
                         std::int64_t client_id,
                         result_handler<message> handler)
{
    impl_->call_message(
        "send_message",
        make_params("conversation", conversation, "text", question, "poll_options", options, "poll_settings", settings, "client_id", client_id),
        std::move(handler));
}

void client::get_poll(std::int64_t conversation, std::int64_t message, result_handler<poll_state> handler)
{
    impl_->call("get_poll", make_params("conversation", conversation, "message", message), std::move(handler));
}

void client::vote_poll(std::int64_t conversation, std::int64_t message, std::int64_t choices, result_handler<poll_state> handler)
{
    impl_->call_observed<poll_state>(
        "vote_poll",
        make_params("conversation", conversation, "message", message, "choices", choices),
        [this, conversation, message](auto reply) { impl_->copy.set_poll(conversation, message, reply, true); },
        std::move(handler));
}

void client::close_poll(std::int64_t conversation, std::int64_t message, result_handler<poll_state> handler)
{
    impl_->call_observed<poll_state>(
        "close_poll",
        make_params("conversation", conversation, "message", message),
        [this, conversation, message](auto reply) { impl_->copy.set_poll(conversation, message, reply, true); },
        std::move(handler));
}

void client::get_poll_voters(
    std::int64_t conversation, std::int64_t message, std::int64_t choice, std::int64_t after, result_handler<poll_voters> handler)
{
    impl_->call(
        "get_poll_voters", make_params("conversation", conversation, "message", message, "choice", choice, "after", after), std::move(handler));
}

void client::send_attachment(outgoing_file file, result_handler<message> handler)
{
    auto name = detail::upload_filename(file.path);
    pending_attachment task{file.client_id ? file.client_id : new_client_id(),
                            file.conversation,
                            0,
                            file.reply_to,
                            0,
                            std::move(file.path),
                            std::move(name),
                            std::move(file.caption),
                            std::move(file.voice)};
    impl_->spawn(impl_->attachments.upload(std::move(task), std::move(handler), std::move(file.progress)));
}

void client::get_pending_attachments(result_handler<std::vector<pending_attachment>> handler)
{
    impl_->spawn(impl_->attachments.restore(std::move(handler)));
}

void client::interrupt_attachment(std::int64_t client_id, bool cancel, result_handler<bool> handler)
{
    impl_->spawn(impl_->attachments.interrupt(client_id, cancel, std::move(handler)));
}

void client::get_attachment(std::int64_t conversation,
                            std::int64_t message,
                            std::int64_t item,
                            std::string path,
                            download_options options,
                            result_handler<std::string> handler)
{
    impl_->spawn(impl_->attachments.download(conversation, message, item, std::move(path), std::move(options), std::move(handler)));
}

void client::set_avatar(std::string data, result_handler<avatar_state> handler) { set_group_avatar(0, std::move(data), std::move(handler)); }

void client::clear_avatar(result_handler<avatar_state> handler) { clear_group_avatar(0, std::move(handler)); }

void client::set_group_avatar(std::int64_t conversation, std::string data, result_handler<avatar_state> handler)
{
    impl_->post(
        [this, conversation, data = std::move(data), handler = std::move(handler)] mutable
        {
            if (!impl_->suppress_callbacks.load())
            {
                impl_->avatars.upload(std::move(data), conversation, std::move(handler));
            }
        });
}

void client::clear_group_avatar(std::int64_t conversation, result_handler<avatar_state> handler)
{
    impl_->post([this, conversation, handler = std::move(handler)] mutable { impl_->avatars.clear(conversation, std::move(handler)); });
}

void client::get_avatar(std::int64_t user, std::int64_t revision, result_handler<avatar> handler)
{
    impl_->post([this, user, revision, handler = std::move(handler)] mutable { impl_->avatars.download(user, 0, revision, std::move(handler)); });
}

void client::get_group_avatar(std::int64_t conversation, std::int64_t revision, result_handler<avatar> handler)
{
    impl_->post([this, conversation, revision, handler = std::move(handler)] mutable
                { impl_->avatars.download(0, conversation, revision, std::move(handler)); });
}

}
