#include "websocket.hpp"
#include "websocket_handshake.hpp"

#include <chat/server_url.hpp>

#include <algorithm>
#include <array>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <memory>
#include <string>
#include <string_view>
#include <system_error>
#include <utility>

#include <openssl/evp.h>
#include <openssl/rand.h>
#include <boost/capy/buffers.hpp>
#include <boost/capy/cond.hpp>
#include <boost/capy/error.hpp>
#include <boost/capy/write.hpp>
#include <boost/http/config.hpp>
#include <boost/http/field.hpp>
#include <boost/http/response_parser.hpp>
#include <boost/http/status.hpp>
#include <boost/corosio/socket_option.hpp>
#include <boost/corosio/timeout.hpp>

namespace chat::detail
{

namespace
{

constexpr std::uint64_t kMaxWebSocketMessageSize = 8 * 1024 * 1024;
constexpr auto kConnectTimeout = std::chrono::seconds{10};

std::error_code websocket_protocol_error() { return std::make_error_code(std::errc::protocol_error); }

bool make_client_key(std::string& key)
{
    std::array<unsigned char, 16> nonce{};
    if (RAND_bytes(nonce.data(), static_cast<int>(nonce.size())) != 1)
    {
        return false;
    }

    std::array<unsigned char, 32> encoded{};
    auto const size = EVP_EncodeBlock(encoded.data(), nonce.data(), static_cast<int>(nonce.size()));
    if (size <= 0)
    {
        return false;
    }

    key.assign(reinterpret_cast<char const*>(encoded.data()), static_cast<std::size_t>(size));
    return true;
}

}

websocket_client::websocket_client(boost::corosio::io_context& io_context, websocket_heartbeat_config heartbeat)
    : resolver_(io_context), socket_(io_context), pump_(stream_, heartbeat, std::numeric_limits<std::size_t>::max())
{
}

boost::capy::io_task<> websocket_client::connect(std::string_view url)
{
    close();
    co_return co_await boost::corosio::timeout(open_transport(url), kConnectTimeout);
}

boost::capy::io_task<> websocket_client::open_transport(std::string_view url)
{
    auto parsed = parse_server_url(url);
    if (!parsed)
    {
        co_return std::make_error_code(std::errc::invalid_argument);
    }

    auto const& host = parsed->host;
    auto service = parsed->port.empty() ? std::string(parsed->tls ? "443" : "80") : parsed->port;
    auto target = parsed->target.empty() ? std::string("/") : parsed->target;
    auto const& host_header = parsed->host_header;

    auto [resolve_ec, endpoints] = co_await resolver_.resolve(host, service);
    if (resolve_ec)
    {
        co_return resolve_ec;
    }

    std::error_code connect_ec = std::make_error_code(std::errc::host_unreachable);
    for (auto const& endpoint : endpoints)
    {
        auto [ec] = co_await socket_.connect(endpoint);
        if (!ec)
        {
            connect_ec.clear();
            break;
        }
        connect_ec = ec;
        socket_.close();
    }
    if (connect_ec)
    {
        co_return connect_ec;
    }

    try
    {
        socket_.set_option(boost::corosio::socket_option::no_delay(true));
    }
    catch (std::system_error const& error)
    {
        socket_.close();
        co_return error.code();
    }

    if (parsed->tls)
    {
        boost::corosio::tls_context tls_context;
        if (auto ec = tls_context.set_default_verify_paths())
        {
            co_return ec;
        }
        if (auto ec = tls_context.set_verify_mode(boost::corosio::tls_verify_mode::peer))
        {
            co_return ec;
        }
        if (auto ec = tls_context.set_min_protocol_version(boost::corosio::tls_version::tls_1_2))
        {
            co_return ec;
        }
        if (auto ec = tls_context.set_alpn({"http/1.1"}))
        {
            co_return ec;
        }
        tls_ = std::make_unique<boost::corosio::openssl_stream>(&socket_, tls_context);
        tls_->set_hostname(host);
        auto [tls_ec] = co_await tls_->handshake(boost::corosio::tls_role::client);
        if (tls_ec)
        {
            socket_.close();
            co_return tls_ec;
        }
        stream_ = boost::capy::any_stream(tls_.get());
    }
    else
    {
        stream_ = boost::capy::any_stream(&socket_);
    }

    auto [handshake_ec] = co_await handshake(target, host_header);
    if (handshake_ec)
    {
        socket_.close();
        co_return handshake_ec;
    }

    if (!pump_.open_client(kMaxWebSocketMessageSize))
    {
        socket_.close();
        co_return std::make_error_code(std::errc::not_enough_memory);
    }
    co_return {};
}

boost::capy::io_task<> websocket_client::handshake(std::string_view target, std::string_view host_header)
{
    std::string key;
    std::string expected_accept;
    if (!make_client_key(key) || !make_websocket_accept(key, expected_accept))
    {
        co_return std::make_error_code(std::errc::io_error);
    }

    std::string request = "GET ";
    request.append(target);
    request.append(" HTTP/1.1\r\nHost: ");
    request.append(host_header);
    request.append("\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: ");
    request.append(key);
    request.append("\r\nSec-WebSocket-Version: 13\r\n\r\n");

    auto [write_ec, written] = co_await boost::capy::write(stream_, boost::capy::const_buffer(request.data(), request.size()));
    if (write_ec)
    {
        co_return write_ec;
    }
    if (written != request.size())
    {
        co_return std::make_error_code(std::errc::io_error);
    }

    auto parser_config = boost::http::make_parser_config(boost::http::parser_config{true});
    boost::http::response_parser parser(parser_config);
    parser.reset();
    parser.start();

    auto [read_ec] = co_await parser.read(stream_);
    if (read_ec)
    {
        co_return read_ec;
    }

    auto const& response = parser.get();
    if (response.status() == boost::http::status::service_unavailable)
    {
        co_return std::make_error_code(std::errc::resource_unavailable_try_again);
    }
    auto const connection = std::string_view(response.value_or(boost::http::field::connection, ""));
    auto const upgrade = std::string_view(response.value_or(boost::http::field::upgrade, ""));
    auto const accept = std::string_view(response.value_or(boost::http::field::sec_websocket_accept, ""));
    if (response.status() != boost::http::status::switching_protocols || !has_websocket_upgrade(connection, upgrade) || accept != expected_accept ||
        parser.has_buffered_data())
    {
        co_return websocket_protocol_error();
    }

    co_return {};
}

boost::capy::io_task<websocket_message> websocket_client::receive()
{
    for (;;)
    {
        if (auto message = pump_.take_message())
        {
            co_return boost::capy::io_result<websocket_message>{std::error_code{}, std::move(*message)};
        }
        if (pump_.deferred_error())
        {
            co_return boost::capy::io_result<websocket_message>{*pump_.deferred_error(), {}};
        }
        if (pump_.consume_interrupt())
        {
            co_return boost::capy::io_result<websocket_message>{std::make_error_code(std::errc::interrupted), {}};
        }
        co_await pump_.advance();
    }
}

std::optional<websocket_message> websocket_client::take_pending_message() { return pump_.take_message(); }

void websocket_client::interrupt_receive() noexcept
{
    if (pump_.request_interrupt())
    {
        socket_.cancel();
    }
}

boost::capy::io_task<> websocket_client::send_text(std::string_view payload) { co_return co_await pump_.send_text(payload); }

void websocket_client::cancel() noexcept
{
    resolver_.cancel();
    socket_.close();
}

void websocket_client::close() noexcept
{
    resolver_.cancel();
    socket_.close();
    pump_.reset();
    stream_ = boost::capy::any_stream{};
    tls_.reset();
}

}
