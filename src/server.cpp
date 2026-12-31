#include <chrono>
#include <memory>
#include <string>
#include <vector>
#include <utility>
#include <string_view>
#include <system_error>

#include <boost/url/parse.hpp>
#include <boost/capy/write.hpp>
#include <boost/capy/ex/work_guard.hpp>
#include <boost/http/field.hpp>
#include <boost/http/config.hpp>
#include <boost/http/status.hpp>
#include <boost/capy/buffers.hpp>
#include <boost/capy/io_task.hpp>
#include <boost/http/version.hpp>
#include <boost/http/serializer.hpp>
#include <boost/corosio/timeout.hpp>
#include <boost/corosio/tcp_socket.hpp>
#include <boost/corosio/socket_option.hpp>
#include <boost/corosio/openssl_stream.hpp>
#include <boost/capy/io/any_stream.hpp>
#include <boost/http/request_parser.hpp>
#include <boost/capy/io/any_read_stream.hpp>
#include <boost/http/io/any_buffer_sink.hpp>
#include <boost/http/io/any_buffer_source.hpp>

#include "server.hpp"
#include "channel_post.hpp"
#include <boost/http/method.hpp>
#include "websocket.hpp"
#include "chat_session.hpp"

namespace
{

constexpr auto kAuthenticationPeriod = std::chrono::seconds(30);
constexpr auto kRejectionPeriod = std::chrono::seconds(5);
constexpr std::size_t kRejectionWorkers = 4;

class connection_slot
{
   public:
    explicit connection_slot(chat_server::connection_slots& slots) : slots_(slots), held_(slots.used < slots.limit)
    {
        if (held_)
        {
            ++slots_.used;
        }
    }

    connection_slot(connection_slot const&) = delete;
    connection_slot& operator=(connection_slot const&) = delete;

    ~connection_slot()
    {
        if (held_)
        {
            --slots_.used;
        }
    }

    bool held() const noexcept { return held_; }

   private:
    chat_server::connection_slots& slots_;
    bool held_;
};

class connection_worker final : public boost::corosio::tcp_server::worker_base
{
   public:
    connection_worker(boost::corosio::io_context& io_context,
                      boost::http::router<boost::http::route_params> router,
                      boost::http::shared_parser_config parser_config,
                      boost::http::shared_serializer_config serializer_config,
                      online_users& users,
                      invite_attempts& invite_attempts,
                      blocking_worker& passwords,
                      database& storage,
                      s3_objects& objects,
                      std::optional<boost::corosio::tls_context> const& tls,
                      chat::detail::websocket_heartbeat_config heartbeat,
                      chat_server::connection_slots& slots)
        : io_context_(io_context),
          slots_(slots),
          socket_(io_context),
          stream_(&socket_),
          heartbeat_config_(heartbeat),
          router_(std::move(router)),
          users_(users),
          invite_attempts_(invite_attempts),
          passwords_(passwords),
          database_(storage),
          objects_(objects),
          parser_(std::move(parser_config)),
          serializer_(std::move(serializer_config))
    {
        if (tls)
        {
            tls_.emplace(&socket_, *tls);
            stream_ = boost::capy::any_stream(&*tls_);
        }
        serializer_.set_message(params_.res);
        params_.req_body = boost::http::any_buffer_source(parser_.source_for(stream_));
        params_.res_body = boost::http::any_buffer_sink(serializer_.sink_for(stream_));
    }

    boost::corosio::tcp_socket& socket() override { return socket_; }

    void run(boost::corosio::tcp_server::launcher launch) override { launch(io_context_.get_executor(), run_session()); }

   private:
    boost::capy::io_task<> send_websocket_upgrade(std::string_view accept)
    {
        params_.res.clear();
        params_.res.set_start_line(boost::http::status::switching_protocols, boost::http::version::http_1_1);
        params_.res.set(boost::http::field::upgrade, "websocket");
        params_.res.set(boost::http::field::connection, "Upgrade");
        params_.res.set(boost::http::field::sec_websocket_accept, accept);
        co_return co_await send_response_head();
    }

    boost::capy::io_task<> send_unavailable()
    {
        params_.res.clear();
        params_.res.set_start_line(boost::http::status::service_unavailable, boost::http::version::http_1_1);
        params_.res.set(boost::http::field::connection, "close");
        params_.res.set(boost::http::field::retry_after, "1");
        params_.res.set(boost::http::field::content_length, "0");
        co_return co_await send_response_head();
    }

    boost::capy::io_task<> send_response_head()
    {
        serializer_.reset();
        serializer_.start();
        while (!serializer_.is_done())
        {
            auto prepared = serializer_.prepare();
            if (prepared.has_error())
            {
                co_return std::error_code(prepared.error());
            }

            if (boost::capy::buffer_empty(*prepared))
            {
                serializer_.consume(0);
                continue;
            }

            auto [ec, written] = co_await boost::capy::write(stream_, *prepared);
            serializer_.consume(written);
            if (ec)
            {
                co_return ec;
            }
        }

        co_return {};
    }

    boost::capy::task<void> run_session()
    {
        connection_slot const slot(slots_);
        try
        {
            socket_.set_option(boost::corosio::socket_option::no_delay(true));
        }
        catch (std::system_error const&)
        {
            socket_.close();
            co_return;
        }
        auto const authentication_deadline = std::chrono::steady_clock::now() + (slot.held() ? kAuthenticationPeriod : kRejectionPeriod);
        if (tls_)
        {
            tls_->reset();
            auto [handshake_ec] = co_await boost::corosio::timeout(tls_->handshake(boost::corosio::tls_role::server), authentication_deadline);
            if (handshake_ec)
            {
                socket_.close();
                co_return;
            }
        }
        auto work = boost::capy::make_work_guard(io_context_.get_executor());
        parser_.reset();
        parser_.start();
        params_.session_data.clear();
        if (!slot.held())
        {
            if (auto [read_ec] = co_await boost::corosio::timeout(parser_.read_header(stream_), authentication_deadline); !read_ec)
            {
                co_await send_unavailable();
            }
            socket_.close();
            co_return;
        }

        for (;;)
        {
            auto [read_ec] = co_await boost::corosio::timeout(parser_.read_header(stream_), authentication_deadline);
            if (read_ec)
            {
                break;
            }

            params_.req = parser_.get();
            params_.route_data.clear();
            params_.res.clear();
            params_.res.set_start_line(boost::http::status::ok, params_.req.version());
            params_.res.set_keep_alive(params_.req.keep_alive());
            serializer_.reset();

            auto parsed_url = boost::urls::parse_uri_reference(params_.req.target());
            if (parsed_url.has_error())
            {
                break;
            }
            params_.url = parsed_url.value();

            std::string accept;
            if (params_.url.encoded_path() == "/ws" && parser_.is_complete() && !parser_.has_buffered_data() &&
                websocket_upgrade_accept(params_.req, accept))
            {
                auto [upgrade_ec] = co_await send_websocket_upgrade(accept);
                if (!upgrade_ec)
                {
                    websocket_connection connection(socket_, boost::capy::any_stream(&stream_), heartbeat_config_);
                    chat_session session(connection, users_, invite_attempts_, passwords_, database_, objects_, authentication_deadline);
                    co_await session.run();
                }
                break;
            }

            if (params_.url.encoded_path().starts_with("/api/v1/bot/") ||
                (params_.req.method() == boost::http::method::post && params_.url.encoded_path().starts_with("/api/v1/channels/")))
            {
                parser_.set_body_limit(UINT64_C(4294967296) + 65536);
                co_await handle_publish_request(params_, database_, users_, objects_);
                break;
            }

            auto route_result = co_await router_.dispatch(params_.req.method(), params_.url, params_);
            if (route_result.failed() || route_result.what() != boost::http::route_what::done)
            {
                break;
            }

            if (!params_.res.keep_alive() || !parser_.is_complete())
            {
                break;
            }

            parser_.start();
        }

        params_.route_data.clear();
        params_.session_data.clear();
        socket_.close();
    }

    boost::corosio::io_context& io_context_;
    chat_server::connection_slots& slots_;
    boost::corosio::tcp_socket socket_;
    std::optional<boost::corosio::openssl_stream> tls_;
    boost::capy::any_stream stream_;
    chat::detail::websocket_heartbeat_config heartbeat_config_;
    boost::http::router<boost::http::route_params> router_;
    online_users& users_;
    invite_attempts& invite_attempts_;
    blocking_worker& passwords_;
    database& database_;
    s3_objects& objects_;
    boost::http::route_params params_;
    boost::http::request_parser parser_;
    boost::http::serializer serializer_;
};

}

chat_server::chat_server(boost::corosio::io_context& io_context,
                         std::size_t worker_count,
                         boost::http::router<boost::http::route_params> router,
                         database& storage,
                         s3_objects& objects,
                         std::optional<boost::corosio::tls_context> tls,
                         chat::detail::websocket_heartbeat_config heartbeat)
    : slots_{worker_count, 0}, server_(io_context, io_context.get_executor())
{
    auto parser_config = boost::http::make_parser_config(boost::http::parser_config{true});
    auto serializer_config = boost::http::make_serializer_config(boost::http::serializer_config{});
    std::vector<std::unique_ptr<boost::corosio::tcp_server::worker_base>> workers;
    workers.reserve(worker_count + kRejectionWorkers);
    for (std::size_t i = 0; i < worker_count + kRejectionWorkers; ++i)
    {
        workers.push_back(std::make_unique<connection_worker>(
            io_context, router, parser_config, serializer_config, users_, invite_attempts_, passwords_, storage, objects, tls, heartbeat, slots_));
    }
    server_.set_workers(std::move(workers));
}

std::error_code chat_server::bind(boost::corosio::endpoint endpoint) { return server_.bind(endpoint); }

void chat_server::start() { server_.start(); }

void chat_server::stop() { server_.stop(); }

void chat_server::join() { server_.join(); }
