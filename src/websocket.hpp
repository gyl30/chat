#ifndef CHAT_SRC_WEBSOCKET_HPP
#define CHAT_SRC_WEBSOCKET_HPP

#include <span>
#include <cstdint>
#include <array>
#include <deque>
#include <memory>
#include <optional>
#include <string>
#include <string_view>

#include <boost/capy/ex/async_event.hpp>
#include <boost/capy/io_task.hpp>
#include <boost/capy/io/any_stream.hpp>
#include <boost/http/request_base.hpp>
#include <boost/corosio/tcp_socket.hpp>
#include <chat/detail/websocket_heartbeat.hpp>
#include <chat/detail/websocket_pump.hpp>

using chat::detail::websocket_message;

bool websocket_upgrade_accept(boost::http::request_base const& request, std::string& accept);

class websocket_connection
{
   public:
    static constexpr std::size_t kMaxBufferedRequests = 64;

    websocket_connection(boost::corosio::tcp_socket& socket, boost::capy::any_stream stream, chat::detail::websocket_heartbeat_config heartbeat = {});

    websocket_connection(websocket_connection const&) = delete;
    websocket_connection& operator=(websocket_connection const&) = delete;
    websocket_connection(websocket_connection&&) = delete;
    websocket_connection& operator=(websocket_connection&&) = delete;

    boost::capy::io_task<websocket_message> receive();
    boost::capy::io_task<> wait_for_activity(std::size_t held_requests = 0);
    std::optional<websocket_message> take_message() { return pump_.take_message(); }

    void interrupt_receive() noexcept;

    void close() noexcept;

    boost::capy::io_task<> close_gracefully(std::uint16_t code);

    boost::capy::io_task<> send_text(std::string_view payload);

   private:
    boost::corosio::tcp_socket& socket_;
    boost::capy::any_stream stream_;
    chat::detail::websocket_pump pump_;
    boost::capy::async_event input_interrupt_;
};

#endif
