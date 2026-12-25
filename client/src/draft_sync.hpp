#ifndef CHAT_CLIENT_SRC_DRAFT_SYNC_HPP
#define CHAT_CLIENT_SRC_DRAFT_SYNC_HPP

#include <cstdint>
#include <optional>
#include <unordered_set>
#include <vector>

#include <chat/client.hpp>
#include <chat/conversation.hpp>

#include "session_host.hpp"

namespace chat::detail
{
class draft_sync
{
   public:
    explicit draft_sync(session_host& host) : host_(host) {}

    void set_local_user(std::int64_t user);
    void save(std::int64_t user, compose_draft value, result_handler<void> done);
    void load(std::int64_t user, result_handler<std::vector<compose_draft>> done);
    sqlite_error clear_sent(std::int64_t conversation, std::int64_t revision);
    void synchronize();
    void apply(conversation_draft const& remote);
    void push();

   private:
    struct local_draft
    {
        conversation_draft value;
        bool synced = false;
    };

    sqlite_database& journal() { return host_.database(); }
    bool ready() const;
    std::optional<local_draft> read_local(std::int64_t conversation);
    void store(conversation_draft const& value, bool synced);
    void publish(conversation_draft const& value);

    session_host& host_;
    std::int64_t local_user_ = 0;
    std::unordered_set<std::int64_t> in_flight_;
};
}

#endif
