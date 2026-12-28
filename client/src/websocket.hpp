#ifndef CHAT_CLIENT_SRC_WEBSOCKET_HPP
#define CHAT_CLIENT_SRC_WEBSOCKET_HPP

#include <array>
#include <cstdint>
#include <deque>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>

#include <chat/detail/websocket_heartbeat.hpp>
#include <chat/detail/websocket_pump.hpp>

#include <boost/capy/io_task.hpp>
#include <boost/capy/io/any_stream.hpp>
#include <boost/corosio/io_context.hpp>
#include <boost/corosio/openssl_stream.hpp>
#include <boost/corosio/resolver.hpp>
#include <boost/corosio/tcp_socket.hpp>

namespace chat::detail
{

class websocket_client
{
   public:
    explicit websocket_client(boost::corosio::io_context& io_context, websocket_heartbeat_config heartbeat = {});

    websocket_client(websocket_client const&) = delete;
    websocket_client& operator=(websocket_client const&) = delete;
    websocket_client(websocket_client&&) = delete;
    websocket_client& operator=(websocket_client&&) = delete;

    boost::capy::io_task<> connect(std::string_view url);
    boost::capy::io_task<websocket_message> receive();
    boost::capy::io_task<> send_text(std::string_view payload);
    std::optional<websocket_message> take_pending_message();

    void interrupt_receive() noexcept;
    void cancel() noexcept;
    void close() noexcept;

   private:
    boost::capy::io_task<> open_transport(std::string_view url);
    boost::capy::io_task<> handshake(std::string_view target, std::string_view host_header);

    boost::corosio::resolver resolver_;
    boost::corosio::tcp_socket socket_;
    std::unique_ptr<boost::corosio::openssl_stream> tls_;
    boost::capy::any_stream stream_;
    websocket_pump pump_;
};

}

#endif
