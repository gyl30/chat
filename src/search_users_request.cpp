#include <cstdint>
#include <string>
#include <utility>
#include <vector>
#include <string_view>

#include <simdjson.h>

#include "chat_session.hpp"
#include "database.hpp"
#include "user_store.hpp"
#include "user_payload.hpp"

namespace
{

struct[[= simdjson::deny_unknown_fields]] search_users_params
{
    std::string query;
};

}

boost::capy::task<simdjson::error_code> chat_session::handle_search_users(json_rpc_request& request, std::string& response)
{
    search_users_params params{};
    if (!request.params.read(params) || params.query.empty())
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }

    auto users = co_await read_db([&, user = *user_id_](sqlite_database& db) { return search_accounts(db, user, params.query); });
    if (!users)
    {
        co_return serialize_json_rpc_error(-32000, "Server error", std::move(request.id), response);
    }
    struct result
    {
        std::vector<user_payload> users;
    };
    result payload;
    payload.users.reserve(users->size());
    for (auto const& user : *users)
    {
        payload.users.emplace_back(user);
    }
    co_return serialize_json_rpc_value(payload, std::move(request.id), response);
}
