#ifndef CHAT_CLIENT_SRC_LOCAL_STORE_HPP
#define CHAT_CLIENT_SRC_LOCAL_STORE_HPP

#include <cstdint>
#include <functional>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include <simdjson.h>

#include <chat/conversation.hpp>
#include <chat/message.hpp>

#include "sqlite_database.hpp"

namespace chat::detail
{
struct list_cursor
{
    std::string epoch;
    std::int64_t revision = 0;
};

struct list_change
{
    bool incomplete = false;
    std::optional<conversation> entry{};
};

struct message_span
{
    std::int64_t revision = 0;
    std::int64_t oldest = 0;
    std::int64_t newest = 0;
    bool complete = false;

    bool reaches(std::int64_t id) const { return revision > 0 && (complete || (oldest > 0 && id >= oldest)); }
};

struct sync_page
{
    std::string epoch;
    std::int64_t revision = 0;
    bool more = false;
    bool reset = false;
    std::int64_t server_time = 0;
    std::vector<conversation_folder> folders;
    std::vector<std::int64_t> removed;
    std::vector<user> people;
    std::vector<conversation> conversations;
};

enum class merge_result
{
    kMerged,
    kOutdated,
    kFailed
};

class local_store
{
   public:
    explicit local_store(std::function<void()> failed) : failed_(std::move(failed)) {}

    void open(sqlite_database const& journal);
    void set_user(std::int64_t user) { user_ = user; }
    std::int64_t user() const { return user_; }
    void erase(std::int64_t user);

    list_cursor cursor();
    conversation_update conversations();
    void merge(simdjson::dom::element reply, sync_page& page);
    list_change receive(simdjson::dom::element body, message const& value);
    list_change read(std::int64_t conversation, std::int64_t message);
    std::uint64_t unread(std::int64_t conversation);
    std::vector<std::int64_t> outdated();

    message_span span(std::int64_t conversation);
    merge_result merge(std::int64_t conversation, std::int64_t since, simdjson::dom::element reply, messages_result const& page);
    void prepend(std::int64_t conversation, std::int64_t before, simdjson::dom::element reply, messages_result const& page);
    void store(simdjson::dom::element body, message const& value);
    void set_reactions(std::int64_t conversation, std::int64_t message, std::int64_t revision, simdjson::dom::element reactions);
    void set_poll(std::int64_t conversation, std::int64_t message, simdjson::dom::element summary, bool own);
    void set_read(std::int64_t conversation, std::int64_t user, std::int64_t message);
    void discard_through(std::int64_t conversation, std::int64_t floor);

    std::optional<std::int64_t> first_unread(std::int64_t conversation);
    messages_result window(std::int64_t conversation, std::int64_t anchor);
    messages_result before(std::int64_t conversation, std::int64_t id);
    messages_result after(std::int64_t conversation, std::int64_t id);

   private:
    bool ready() const { return user_ > 0 && db_.is_open() && !broken_; }
    void report(sqlite_error const& error);
    template <class... TArgs>
    bool run(std::string_view sql, TArgs const&... args);
    template <class... TArgs>
    std::optional<std::string> value(std::string_view sql, TArgs const&... args);
    template <class T, class... TArgs>
    std::vector<T> bodies(std::string_view sql, TArgs const&... args);
    template <class T>
    std::optional<T> parse(std::string_view body);
    template <class TWrite>
    bool transact(TWrite write);
    messages_result page(std::int64_t conversation, std::vector<message> messages);
    bool upsert(simdjson::dom::element body, message const& value);
    bool patch_quotes(message const& value);
    bool patch_people(simdjson::dom::element people);
    bool drop_through(std::int64_t conversation, std::int64_t floor);

    std::function<void()> failed_;
    bool broken_ = false;
    std::int64_t user_ = 0;
    sqlite_database db_;
    simdjson::dom::parser parser_;
};
}

#endif
