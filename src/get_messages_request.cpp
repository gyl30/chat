#include <cstdint>
#include <limits>
#include <optional>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#include <simdjson.h>

#include "chat_session.hpp"
#include "message_payload.hpp"
#include "database.hpp"
#include "message_history.hpp"
#include "json_codec.hpp"

namespace
{

struct get_messages_params
{
    std::int64_t conversation = 0;
    std::optional<std::int64_t> before;
    std::optional<std::int64_t> after;
    std::optional<std::int64_t> around;
    std::optional<std::string> query;
    std::optional<std::string> category;
    std::optional<bool> capture_unread;
    std::optional<std::int64_t> limit;
    std::optional<std::int64_t> since;
    std::optional<std::int64_t> thread;
};

struct search_all_params
{
    std::optional<std::string> query;
    std::optional<std::int64_t> before;
    std::optional<std::int64_t> conversation;
    std::optional<std::string> category;
    std::optional<std::int64_t> sender;
    std::optional<std::int64_t> start;
    std::optional<std::int64_t> end;
    std::optional<bool> mentions_me;
};

struct bookmark_params
{
    std::int64_t message = 0;
    std::optional<bool> bookmarked;
};

struct bookmark_list_params
{
    std::optional<std::string> query;
    std::optional<std::int64_t> before;
};

struct messages_result
{
    std::vector<message_payload> messages;
    std::vector<chat::read_position> read_positions;
    bool has_more;
    bool has_newer;
    std::int64_t visible_after;
    bool hidden;
    std::optional<std::int64_t> first_unread;
};

struct message_changes_result
{
    std::vector<message_payload> messages;
    std::vector<chat::read_position> read_positions;
    bool has_more;
    bool has_newer;
    std::int64_t visible_after;
    bool hidden;
    std::optional<std::int64_t> first_unread;
    std::int64_t revision;
    bool reset;
};

bool valid_search(std::string_view query) { return !query.empty() && query.size() <= 1024 && !query.contains('\0'); }

}

boost::capy::task<simdjson::error_code> chat_session::handle_get_messages(json_rpc_request& request, std::string& response)
{
    get_messages_params params{};
    bool const searching = request.method == "search_messages";
    bool const parsed = request.params.read(params);
    auto const category = params.category ? chat::parse_message_category(*params.category) : std::nullopt;
    auto const limit = params.limit.value_or(kMessageHistoryPageSize);
    if (!parsed || (params.category && !category) || params.conversation <= 0 || (params.before && *params.before <= 0) ||
        (params.thread && (*params.thread <= 0 || searching || category || params.after || params.around || params.since || params.capture_unread.value_or(false))) ||
        (params.after && (*params.after < 0 || params.before)) ||
        (params.around && (*params.around <= 0 || params.before || params.after || searching || category)) || (category && params.after) ||
        (params.capture_unread.value_or(false) && (searching || params.before || params.after || params.around || category)) ||
        (params.query && (!valid_search(*params.query) || (!searching && !category))) || (searching && (!params.query || params.after || category)) ||
        (params.limit && (!category || limit < 1 || limit > static_cast<std::int64_t>(kMessageHistoryPageSize))) ||
        (params.since && (*params.since < 0 || searching || category || params.before || params.after || params.around)))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }

    auto read = [&, user = *user_id_](sqlite_database& db)
    {
        return read_message_history(db,
                                    user,
                                    {.conversation = params.conversation,
                                     .before = params.before,
                                     .after = params.after,
                                     .search = params.query ? std::string_view(*params.query) : "",
                                     .around = params.around,
                                     .category = category,
                                     .capture_unread = params.capture_unread.value_or(false),
                                     .limit = static_cast<std::size_t>(limit),
                                     .since = params.since,
                                     .thread = params.thread});
    };
    auto history = params.thread || category || searching || params.around ? co_await database_.read(read) : co_await read_db(read);
    if (!history || !*history)
    {
        co_return history
            ? serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Conversation unavailable", std::move(request.id), response)
            : serialize_json_rpc_server_error(std::move(request.id), response);
    }
    auto& page = **history;
    std::vector<message_payload> messages;
    messages.reserve(page.messages.size());
    for (auto const& message : page.messages)
    {
        messages.push_back(make_message_payload(message, true));
    }
    auto const reply = [&]<class TResult>(std::type_identity<TResult>, auto... extra)
    {
        return serialize_json_rpc_value(TResult{std::move(messages),
                                                std::move(page.read_positions),
                                                page.has_more,
                                                page.has_newer,
                                                page.visible_after,
                                                page.hidden,
                                                page.first_unread,
                                                extra...},
                                        std::move(request.id),
                                        response);
    };
    co_return params.since ? reply(std::type_identity<message_changes_result>{}, page.revision, page.reset)
                           : reply(std::type_identity<messages_result>{});
}

boost::capy::task<simdjson::error_code> chat_session::handle_search_all_messages(json_rpc_request& request, std::string& response)
{
    search_all_params params{};
    bool const parsed = request.params.read(params);
    auto const category = params.category ? chat::parse_message_category(*params.category) : chat::message_category::kAll;
    if (!parsed || !category || (params.query && !valid_search(*params.query)) || (params.before && *params.before <= 0) ||
        (params.conversation && *params.conversation <= 0) || (params.sender && *params.sender <= 0) ||
        (params.start && params.end && *params.start >= *params.end) ||
        (!params.query && !params.conversation && *category == chat::message_category::kAll && !params.sender && !params.start && !params.end &&
         !params.mentions_me.value_or(false)))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    chat::message_search_filter filter{
        params.query.value_or(""), params.conversation, *category, params.sender, params.start, params.end, params.mentions_me.value_or(false)};
    auto result =
        co_await database_.read([&, user = *user_id_](sqlite_database& db) { return search_all_messages(db, user, filter, params.before); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_return serialize_json_rpc_value(*result, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_message_search_scopes(json_rpc_request& request, std::string& response)
{
    auto scopes = co_await database_.read([user = *user_id_](sqlite_database& db) { return read_message_search_scopes(db, user); });
    if (!scopes)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_return serialize_json_rpc_value(*scopes, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_message_bookmarks(json_rpc_request& request, std::string& response)
{
    if (request.method == "list_message_bookmarks")
    {
        bookmark_list_params params;
        if (!request.params.read(params) || (params.query && !valid_search(*params.query)) || (params.before && *params.before <= 0))
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        auto page = co_await database_.read(
            [&, user = *user_id_, login = login_id_](sqlite_database& db) -> std::expected<chat::bookmark_page, sqlite_error>
            {
                auto snapshot = sqlite_transaction::begin_read(db);
                if (!snapshot)
                {
                    return std::unexpected(std::move(snapshot.error()));
                }
                auto active = login_active(db, login, epoch_milliseconds());
                if (!active)
                {
                    return std::unexpected(std::move(active.error()));
                }
                if (!*active)
                {
                    return std::unexpected(sqlite_error{SQLITE_AUTH, "Login session no longer valid"});
                }
                return read_message_bookmarks(db, user, params.query ? std::string_view(*params.query) : "", params.before);
            });
        if (!page)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        co_return serialize_json_rpc_value(*page, std::move(request.id), response);
    }

    bookmark_params params;
    bool const setting = request.method == "set_message_bookmark";
    if (!request.params.read(params) || params.message <= 0 || params.bookmarked.has_value() != setting)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (!setting)
    {
        auto exists = co_await read_db([&, user = *user_id_](sqlite_database& db) { return has_message_bookmark(db, user, params.message); });
        if (!exists)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        co_return serialize_json_rpc_value(chat::bookmark_state{params.message, *exists}, std::move(request.id), response);
    }

    auto changed =
        co_await run_db([&, user = *user_id_](sqlite_database& db) { return set_message_bookmark(db, user, params.message, *params.bookmarked); });
    if (!changed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*changed)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kMessageUnavailable, "Message unavailable", std::move(request.id), response);
    }
    if (**changed)
    {
        struct notification
        {
            std::int64_t message;
        };
        if (std::string json; !json_rpc_notification("message_bookmark_changed", notification{params.message}).get(json))
        {
            publish_to_user(*user_id_, json);
        }
    }
    co_return serialize_json_rpc_value(chat::bookmark_state{params.message, *params.bookmarked}, std::move(request.id), response);
}
