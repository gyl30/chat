#ifndef CHAT_CLIENT_SRC_LOCAL_COPY_HPP
#define CHAT_CLIENT_SRC_LOCAL_COPY_HPP

#include <cstdint>
#include <stop_token>
#include <string>
#include <string_view>

#include <chat/client.hpp>

#include "local_store.hpp"
#include "message_sync.hpp"
#include "session_host.hpp"

namespace chat::detail
{
class local_copy
{
   public:
    explicit local_copy(session_host& host);

    void open(sqlite_database const& journal) { store_.open(journal); }
    void show(std::int64_t user);
    void start();
    void stop();
    void forget();
    void erase(std::int64_t user) { store_.erase(user); }

    void request_sync();
    void observe(std::string_view method, simdjson::dom::element fields);
    message accept(simdjson::dom::element response);
    void set_read(std::int64_t conversation, std::int64_t user, std::int64_t message);
    void clear_history(std::int64_t conversation, std::int64_t through) { store_.discard_through(conversation, through); }
    void set_reactions(simdjson::dom::element update);
    void set_poll(std::int64_t conversation, std::int64_t message, simdjson::dom::element update, bool own);
    message_sync& messages() { return messages_; }

   private:
    void send(std::int64_t since);
    void receive(std::int64_t since, simdjson::dom::element reply);
    void finish();
    void apply(list_change change);
    void schedule_sync();

    session_host& host_;
    local_store store_;
    message_sync messages_{host_, store_};
    conversation_update pending_;
    std::string epoch_;
    std::stop_source timer_;
    bool started_ = false;
    bool in_flight_ = false;
    bool again_ = false;
    bool first_ = false;
    bool scheduled_ = false;
};
}

#endif
