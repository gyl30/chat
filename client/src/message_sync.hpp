#ifndef CHAT_CLIENT_SRC_MESSAGE_SYNC_HPP
#define CHAT_CLIENT_SRC_MESSAGE_SYNC_HPP

#include <cstdint>
#include <functional>
#include <set>
#include <vector>

#include <chat/client.hpp>

#include "local_store.hpp"
#include "session_host.hpp"

namespace chat::detail
{
class message_sync
{
   public:
    message_sync(session_host& host, local_store& store) : host_(host), store_(store) {}

    void start() { caught_up_.clear(); }
    void open(history_position position, result_handler<messages_result> handler);
    void refresh(std::int64_t conversation, std::int64_t after, result_handler<messages_result> handler);
    void older(std::int64_t conversation, std::int64_t before, result_handler<messages_result> handler);
    void refresh_outdated() { refresh_next(store_.outdated()); }

   private:
    using fetch_handler = std::function<void(std::expected<messages_result, error>, bool merged)>;

    bool online() const { return host_.can_send() && host_.remote_user() != 0; }
    void fetch(std::int64_t conversation, bool capture_unread, fetch_handler handler);
    void request(request_params params, result_handler<messages_result> handler);
    void refresh_next(std::vector<std::int64_t> conversations);

    session_host& host_;
    local_store& store_;
    std::set<std::int64_t> caught_up_;
};
}

#endif
