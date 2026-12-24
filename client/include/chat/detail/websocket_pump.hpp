#ifndef CHAT_CLIENT_INCLUDE_CHAT_DETAIL_WEBSOCKET_PUMP_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_DETAIL_WEBSOCKET_PUMP_HPP

#include <algorithm>
#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <deque>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <system_error>
#include <utility>

#include <openssl/rand.h>
#include <wslay/wslay.h>
#include <boost/capy/buffers.hpp>
#include <boost/capy/cond.hpp>
#include <boost/capy/error.hpp>
#include <boost/capy/io/any_stream.hpp>
#include <boost/capy/io_task.hpp>
#include <boost/capy/write.hpp>
#include <boost/corosio/timeout.hpp>

#include <chat/detail/websocket_heartbeat.hpp>

namespace chat::detail
{
struct websocket_message
{
    enum class type
    {
        kText,
        kClose,
    };

    type message_type = type::kText;
    std::string payload;
};

class websocket_pump
{
   public:
    static constexpr std::size_t kInputBufferSize = 4096;

    websocket_pump(boost::capy::any_stream& stream, websocket_heartbeat_config heartbeat, std::size_t max_buffered_messages)
        : stream_(stream), heartbeat_(heartbeat), max_buffered_messages_(max_buffered_messages)
    {
    }

    websocket_pump(websocket_pump const&) = delete;
    websocket_pump& operator=(websocket_pump const&) = delete;

    bool open_server(std::uint64_t max_message_size)
    {
        wslay_event_callbacks callbacks = make_callbacks();
        return open(wslay_event_context_server_init, callbacks, max_message_size);
    }

    bool open_client(std::uint64_t max_message_size)
    {
        wslay_event_callbacks callbacks = make_callbacks();
        callbacks.genmask_callback = &genmask_callback;
        return open(wslay_event_context_client_init, callbacks, max_message_size);
    }

    void reset()
    {
        context_.reset();
        input_ = {};
        messages_.clear();
        deferred_error_.reset();
        reading_ = false;
        interrupt_requested_ = false;
    }

    bool is_open() const noexcept { return static_cast<bool>(context_); }
    std::size_t buffered() const noexcept { return messages_.size(); }
    std::optional<std::error_code> const& deferred_error() const noexcept { return deferred_error_; }

    std::optional<websocket_message> take_message()
    {
        if (messages_.empty())
        {
            return std::nullopt;
        }
        auto message = std::move(messages_.front());
        messages_.pop_front();
        return message;
    }

    bool request_interrupt() noexcept
    {
        interrupt_requested_ = true;
        return reading_ && !heartbeat_.pending();
    }

    bool consume_interrupt() noexcept
    {
        if (interrupt_requested_ && !heartbeat_.pending())
        {
            interrupt_requested_ = false;
            return true;
        }
        return false;
    }

    bool heartbeat_pending() const noexcept { return heartbeat_.pending(); }

    boost::capy::io_task<> advance()
    {
        auto [ec] = co_await read_input();
        if (ec)
        {
            deferred_error_ = ec;
        }
        co_return ec;
    }

    boost::capy::io_task<> send_text(std::string_view payload)
    {
        if (!context_)
        {
            co_return std::make_error_code(std::errc::not_connected);
        }
        if (deferred_error_)
        {
            co_return *deferred_error_;
        }
        if (auto ec = poll_heartbeat())
        {
            co_return ec;
        }
        if (heartbeat_.pending())
        {
            auto [flush_ec] = co_await flush();
            if (flush_ec)
            {
                co_return flush_ec;
            }
            while (heartbeat_.pending())
            {
                auto [ec] = co_await read_input();
                if (ec)
                {
                    deferred_error_ = ec;
                    co_return ec;
                }
            }
        }

        wslay_event_msg message{};
        message.opcode = WSLAY_TEXT_FRAME;
        message.msg = reinterpret_cast<std::uint8_t const*>(payload.data());
        message.msg_length = payload.size();
        if (wslay_event_queue_msg(context_.get(), &message) != 0)
        {
            co_return protocol_error();
        }
        co_return co_await flush();
    }

    boost::capy::io_task<> send_close(std::uint16_t code)
    {
        if (!context_)
        {
            co_return std::make_error_code(std::errc::not_connected);
        }
        if (deferred_error_)
        {
            co_return *deferred_error_;
        }
        if (wslay_event_queue_close(context_.get(), code, nullptr, 0) != 0)
        {
            co_return protocol_error();
        }
        co_return co_await flush();
    }

   private:
    struct context_deleter
    {
        void operator()(wslay_event_context* context) const noexcept { wslay_event_context_free(context); }
    };

    using context_ptr = std::unique_ptr<wslay_event_context, context_deleter>;
    using init_function = int (*)(wslay_event_context_ptr*, wslay_event_callbacks const*, void*);

    static std::error_code protocol_error() { return std::make_error_code(std::errc::protocol_error); }

    wslay_event_callbacks make_callbacks()
    {
        wslay_event_callbacks callbacks{};
        callbacks.recv_callback = &receive_callback;
        callbacks.on_msg_recv_callback = &message_callback;
        return callbacks;
    }

    bool open(init_function init, wslay_event_callbacks const& callbacks, std::uint64_t max_message_size)
    {
        wslay_event_context_ptr context = nullptr;
        if (init(&context, &callbacks, this) != 0)
        {
            return false;
        }
        wslay_event_config_set_max_recv_msg_length(context, max_message_size);
        context_.reset(context);
        heartbeat_.reset(websocket_heartbeat::clock::now());
        return true;
    }

    boost::capy::io_task<> read_input()
    {
        if (!context_)
        {
            co_return std::make_error_code(std::errc::not_connected);
        }
        if (deferred_error_)
        {
            co_return *deferred_error_;
        }
        if (wslay_event_want_read(context_.get()) == 0)
        {
            co_return boost::capy::make_error_code(boost::capy::error::eof);
        }
        if (auto ec = poll_heartbeat())
        {
            co_return ec;
        }
        if (wslay_event_want_write(context_.get()) != 0)
        {
            auto [ec] = co_await flush();
            if (ec)
            {
                co_return ec;
            }
        }

        std::size_t size = 0;
        reading_ = true;
        auto [ec] = co_await boost::corosio::timeout(read_once(size), heartbeat_.deadline());
        reading_ = false;
        if (size != 0)
        {
            input_ = std::span<std::uint8_t const>(input_buffer_.data(), size);
            if (wslay_event_recv(context_.get()) != 0 || (!input_.empty() && wslay_event_want_read(context_.get()) != 0))
            {
                input_ = {};
                co_return protocol_error();
            }
            input_ = {};
        }

        auto const interrupted = interrupt_requested_ && ec == boost::capy::cond::canceled;
        if (heartbeat_.expired(websocket_heartbeat::clock::now()))
        {
            deferred_error_ = boost::capy::make_error_code(boost::capy::error::timeout);
        }
        else if (ec && ec != boost::capy::cond::timeout && !interrupted)
        {
            deferred_error_ = ec;
        }
        else if (!ec && size == 0)
        {
            deferred_error_ = std::make_error_code(std::errc::connection_reset);
        }
        if (deferred_error_)
        {
            co_return *deferred_error_;
        }

        auto [flush_ec] = co_await flush();
        if (flush_ec)
        {
            co_return flush_ec;
        }
        if (wslay_event_get_close_received(context_.get()) != 0)
        {
            co_return boost::capy::make_error_code(boost::capy::error::eof);
        }
        co_return {};
    }

    boost::capy::io_task<> read_once(std::size_t& transferred)
    {
        auto [ec, size] = co_await stream_.read_some(boost::capy::mutable_buffer(input_buffer_.data(), input_buffer_.size()));
        transferred = size;
        co_return ec;
    }

    std::error_code poll_heartbeat()
    {
        auto const now = websocket_heartbeat::clock::now();
        if (heartbeat_.expired(now))
        {
            return boost::capy::make_error_code(boost::capy::error::timeout);
        }
        if (heartbeat_.probe_due(now))
        {
            auto const token = heartbeat_.start_probe(now);
            wslay_event_msg message{};
            message.opcode = WSLAY_PING;
            message.msg = token.data();
            message.msg_length = token.size();
            if (wslay_event_queue_msg(context_.get(), &message) != 0)
            {
                return protocol_error();
            }
        }
        return {};
    }

    boost::capy::io_task<> flush()
    {
        if (auto ec = poll_heartbeat())
        {
            co_return ec;
        }
        auto const now = websocket_heartbeat::clock::now();
        auto const write_deadline = heartbeat_.pending() ? std::min(heartbeat_.deadline(), now + heartbeat_.grace()) : now + heartbeat_.grace();
        std::array<std::uint8_t, kInputBufferSize> output{};

        while (wslay_event_want_write(context_.get()) != 0)
        {
            if (websocket_heartbeat::clock::now() >= write_deadline)
            {
                co_return boost::capy::make_error_code(boost::capy::error::timeout);
            }
            auto const result = wslay_event_write(context_.get(), output.data(), output.size());
            if (result <= 0)
            {
                co_return protocol_error();
            }
            auto const size = static_cast<std::size_t>(result);
            auto [ec, written] =
                co_await boost::corosio::timeout(boost::capy::write(stream_, boost::capy::const_buffer(output.data(), size)), write_deadline);
            if (ec)
            {
                co_return ec;
            }
            if (written != size)
            {
                co_return std::make_error_code(std::errc::io_error);
            }
        }
        co_return {};
    }

    static ssize_t receive_callback(wslay_event_context_ptr context, std::uint8_t* buffer, std::size_t size, int, void* user_data)
    {
        auto& self = *static_cast<websocket_pump*>(user_data);
        if (self.input_.empty())
        {
            wslay_event_set_error(context, WSLAY_ERR_WOULDBLOCK);
            return -1;
        }
        auto const copied = std::min(size, self.input_.size());
        std::memcpy(buffer, self.input_.data(), copied);
        self.input_ = self.input_.subspan(copied);
        return static_cast<ssize_t>(copied);
    }

    static int genmask_callback(wslay_event_context_ptr, std::uint8_t* buffer, std::size_t size, void*)
    {
        return RAND_bytes(buffer, static_cast<int>(size)) == 1 ? 0 : -1;
    }

    static void message_callback(wslay_event_context_ptr, wslay_event_on_msg_recv_arg const* message, void* user_data)
    {
        auto& self = *static_cast<websocket_pump*>(user_data);
        websocket_message result;
        if (message->opcode == WSLAY_TEXT_FRAME)
        {
            if (self.messages_.size() >= self.max_buffered_messages_)
            {
                self.deferred_error_ = std::make_error_code(std::errc::no_buffer_space);
                return;
            }
            result.message_type = websocket_message::type::kText;
            if (message->msg_length != 0)
            {
                result.payload.assign(reinterpret_cast<char const*>(message->msg), message->msg_length);
            }
        }
        else if (message->opcode == WSLAY_PONG)
        {
            self.heartbeat_.pong(std::span<std::uint8_t const>(message->msg, message->msg_length), websocket_heartbeat::clock::now());
            return;
        }
        else if (message->opcode == WSLAY_CONNECTION_CLOSE)
        {
            result.message_type = websocket_message::type::kClose;
        }
        else
        {
            return;
        }
        self.messages_.push_back(std::move(result));
    }

    boost::capy::any_stream& stream_;
    context_ptr context_;
    websocket_heartbeat heartbeat_;
    std::size_t max_buffered_messages_;
    std::optional<std::error_code> deferred_error_;
    std::array<std::uint8_t, kInputBufferSize> input_buffer_{};
    std::span<std::uint8_t const> input_;
    std::deque<websocket_message> messages_;
    bool reading_ = false;
    bool interrupt_requested_ = false;
};
}

#endif
