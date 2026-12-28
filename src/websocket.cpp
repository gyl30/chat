#include <chrono>
#include <cstdint>
#include <cstring>
#include <utility>
#include <algorithm>
#include <system_error>

#include <openssl/evp.h>
#include <boost/capy/cond.hpp>
#include <boost/corosio/timeout.hpp>
#include <chat/detail/websocket_limits.hpp>
#include <boost/capy/error.hpp>
#include <boost/capy/write.hpp>
#include <boost/http/field.hpp>
#include <boost/http/method.hpp>
#include <boost/capy/buffers.hpp>
#include <boost/http/version.hpp>
#include <boost/capy/io_result.hpp>

#include "websocket.hpp"
#include "websocket_handshake.hpp"

namespace
{

using chat::detail::websocket_heartbeat;
constexpr std::size_t kMaxBufferedRequests = 64;
constexpr std::chrono::seconds kCloseDrainPeriod{1};

bool valid_websocket_key(std::string_view key)
{
    if (key.size() != 24)
    {
        return false;
    }

    std::array<unsigned char, 32> decoded{};
    auto const size = EVP_DecodeBlock(decoded.data(), reinterpret_cast<unsigned char const*>(key.data()), static_cast<int>(key.size()));
    if (size < 0)
    {
        return false;
    }

    int decoded_size = size;
    for (auto it = key.rbegin(); it != key.rend() && *it == '='; ++it)
    {
        --decoded_size;
    }
    return decoded_size == 16;
}

}

bool websocket_upgrade_accept(boost::http::request_base const& request, std::string& accept)
{
    if (request.method() != boost::http::method::get || request.version() != boost::http::version::http_1_1 ||
        !request.exists(boost::http::field::host))
    {
        return false;
    }

    auto const connection = std::string_view(request.value_or(boost::http::field::connection, ""));
    auto const upgrade = std::string_view(request.value_or(boost::http::field::upgrade, ""));
    auto const version = chat::detail::trim_http_whitespace(std::string_view(request.value_or(boost::http::field::sec_websocket_version, "")));
    auto const key = chat::detail::trim_http_whitespace(std::string_view(request.value_or(boost::http::field::sec_websocket_key, "")));

    return chat::detail::has_websocket_upgrade(connection, upgrade) && version == "13" && valid_websocket_key(key) &&
           chat::detail::make_websocket_accept(key, accept);
}

websocket_connection::websocket_connection(boost::corosio::tcp_socket& socket,
                                           boost::capy::any_stream stream,
                                           chat::detail::websocket_heartbeat_config heartbeat)
    : socket_(socket),
      stream_(std::move(stream)),
      pump_(stream_, heartbeat, kMaxBufferedRequests + chat::detail::websocket_pump::kInputBufferSize / 6 + 1)
{
    pump_.open_server(chat::detail::kMaxWebsocketRequestSize);
}

boost::capy::io_task<websocket_message> websocket_connection::receive()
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
        co_await wait_for_activity();
    }
}

boost::capy::io_task<> websocket_connection::wait_for_activity()
{
    if (pump_.deferred_error())
    {
        co_return *pump_.deferred_error();
    }
    if (pump_.consume_interrupt())
    {
        co_return {};
    }
    if (pump_.buffered() >= kMaxBufferedRequests && !pump_.heartbeat_pending())
    {
        input_interrupt_.clear();
        auto [ec] = co_await input_interrupt_.wait();
        if (!ec && !socket_.is_open())
        {
            ec = std::make_error_code(std::errc::not_connected);
        }
        co_return ec;
    }
    co_return co_await pump_.advance();
}

void websocket_connection::interrupt_receive() noexcept
{
    auto const cancel_read = pump_.request_interrupt();
    input_interrupt_.set();
    if (cancel_read)
    {
        socket_.cancel();
    }
}

boost::capy::io_task<> websocket_connection::send_text(std::string_view payload) { co_return co_await pump_.send_text(payload); }

void websocket_connection::close() noexcept
{
    socket_.close();
    input_interrupt_.set();
}

boost::capy::io_task<> websocket_connection::close_gracefully(std::uint16_t code)
{
    auto [ec] = co_await pump_.send_close(code);
    if (!ec)
    {
        auto drain = [this]() -> boost::capy::io_task<>
        {
            for (;;)
            {
                auto [read_ec] = co_await pump_.advance();
                while (pump_.take_message())
                {
                }
                if (read_ec)
                {
                    co_return {};
                }
            }
        };
        co_await boost::corosio::timeout(drain(), std::chrono::steady_clock::now() + kCloseDrainPeriod);
    }
    close();
    co_return ec;
}
