#ifndef CHAT_CLIENT_SRC_SESSION_HOST_HPP
#define CHAT_CLIENT_SRC_SESSION_HOST_HPP

#include <chrono>
#include <cstdint>
#include <expected>
#include <functional>
#include <stop_token>
#include <string>
#include <vector>

#include <boost/capy/task.hpp>

#include <chat/client.hpp>
#include <chat/error.hpp>

#include "rpc_channel.hpp"
#include "sqlite_database.hpp"

namespace chat::detail
{
class session_host
{
   public:
    virtual ~session_host() = default;
    virtual sqlite_database& database() = 0;
    virtual std::int64_t remote_user() const = 0;
    virtual std::uint64_t connection_serial() const = 0;
    virtual bool can_send() const = 0;
    virtual void send_request(std::string method, request_params params, response_handler handler) = 0;
    virtual void report_error(error const& value) = 0;
    virtual bool shutting_down() const = 0;
    virtual std::int64_t pending_request_id() const = 0;
    virtual void spawn(boost::capy::task<> task) = 0;
    virtual void search_scopes(result_handler<std::vector<message_search_scope>> handler) = 0;
    virtual void publish_outbox(pending_text item) = 0;
    virtual void publish_draft(compose_draft value) = 0;
    virtual void deliver_message(message value) = 0;
    virtual message accept_message(simdjson::dom::element response) = 0;
    virtual void publish_conversations(std::expected<conversation_update, error> update) = 0;
    virtual void run_after(std::chrono::milliseconds delay, std::stop_token stop, std::function<void()> action) = 0;
};
}

#endif
