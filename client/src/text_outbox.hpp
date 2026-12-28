#ifndef CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP
#define CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP

#include <cstdint>
#include <expected>
#include <unordered_map>
#include <vector>

#include <chat/client.hpp>

#include "draft_sync.hpp"
#include "session_host.hpp"

namespace chat::detail
{
class text_outbox
{
   public:
    text_outbox(session_host& host, draft_sync& drafts) : host_(host), drafts_(drafts) {}

    void set_local_user(std::int64_t user) { local_user_ = user; }
    void clear_deferred() { deferred_.clear(); }

    void flush();
    void conversation_unavailable(std::int64_t conversation);
    void queue(pending_text item, std::int64_t draft_revision, result_handler<void> handler);
    void list(result_handler<std::vector<pending_text>> handler);
    void change(std::int64_t id, bool discard, result_handler<void> handler);

   private:
    sqlite_database& journal() { return host_.database(); }
    void send(pending_text item);
    void publish_current(std::int64_t client_id);
    std::expected<std::vector<pending_text>, error> read_pending();
    std::expected<std::vector<pending_text>, error> read_ready();
    pending_text read_row(sqlite_statement const& row) const;
    static std::expected<std::vector<pending_text>, error> pending_rows(std::expected<std::vector<pending_text>, sqlite_error> rows);

    session_host& host_;
    draft_sync& drafts_;
    std::int64_t local_user_ = 0;
    std::unordered_map<std::int64_t, std::int64_t> sending_;
    std::unordered_map<std::int64_t, std::int64_t> deferred_;
};
}

#endif
