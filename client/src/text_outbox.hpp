#ifndef CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP
#define CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP

#include <cstdint>
#include <expected>
#include <unordered_map>
#include <vector>

#include <chat/client.hpp>

#include "session_host.hpp"

namespace chat::detail
{
class text_outbox
{
   public:
    explicit text_outbox(session_host& host) : host_(host) {}

    std::int64_t local_user() const { return local_user_; }
    void set_local_user(std::int64_t user) { local_user_ = user; }
    void clear_deferred() { deferred_.clear(); }

    void flush();
    void conversation_unavailable(std::int64_t conversation);
    void queue(pending_text item, std::int64_t draft_revision, result_handler<void> handler);
    void list(result_handler<std::vector<pending_text>> handler);
    void change(std::int64_t id, bool discard, result_handler<void> handler);
    void save_draft(std::int64_t user, compose_draft value, result_handler<void> done);
    void load_drafts(std::int64_t user, result_handler<std::vector<compose_draft>> done);

   private:
    sqlite_database& journal() { return host_.database(); }
    void send(pending_text item);
    void publish_current(std::int64_t client_id);
    std::expected<std::vector<pending_text>, error> read_pending();
    std::expected<std::vector<pending_text>, error> read_ready();
    pending_text read_row(sqlite_statement const& row) const;
    static std::expected<std::vector<pending_text>, error> pending_rows(std::expected<std::vector<pending_text>, sqlite_error> rows);

    session_host& host_;
    std::int64_t local_user_ = 0;
    std::unordered_map<std::int64_t, std::int64_t> sending_;
    std::unordered_map<std::int64_t, std::int64_t> deferred_;
};
}

#endif
