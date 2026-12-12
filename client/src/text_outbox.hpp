#ifndef CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP
#define CHAT_CLIENT_SRC_TEXT_OUTBOX_HPP

#include <cstdint>
#include <expected>
#include <unordered_map>
#include <vector>

#include <chat/client.hpp>

#include "rpc_channel.hpp"
#include "sqlite_database.hpp"

namespace chat::detail
{
class outbox_host
{
   public:
    virtual ~outbox_host() = default;
    virtual sqlite_database& database() = 0;
    virtual std::int64_t remote_user() const = 0;
    virtual std::uint64_t connection_serial() const = 0;
    virtual bool can_send() const = 0;
    virtual void send_request(std::string method, request_params params, response_handler handler) = 0;
    virtual void search_scopes(result_handler<std::vector<message_search_scope>> handler) = 0;
    virtual void publish_outbox(pending_text item) = 0;
    virtual void deliver_message(message value) = 0;
    virtual void report_error(error const& value) = 0;
};

class text_outbox
{
   public:
    explicit text_outbox(outbox_host& host) : host_(host) {}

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
    std::expected<std::vector<pending_text>, error> read_pending();
    std::expected<std::vector<pending_text>, error> read_ready();
    std::expected<std::vector<pending_text>, error> read_rows(std::expected<sqlite_statement, sqlite_error> query);

    outbox_host& host_;
    std::int64_t local_user_ = 0;
    std::unordered_map<std::int64_t, std::int64_t> sending_;
    std::unordered_map<std::int64_t, std::int64_t> deferred_;
};
}

#endif
