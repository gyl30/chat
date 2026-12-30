#include <cstdint>
#include <string>
#include <utility>

#include <simdjson.h>

#include "chat_session.hpp"
#include "conversation_store.hpp"

namespace
{

struct sync_params
{
    std::int64_t since = 0;
};

}

boost::capy::task<simdjson::error_code> chat_session::handle_sync(json_rpc_request& request, std::string& response)
{
    sync_params params;
    if (!request.params.read(params) || params.since < 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto changes = co_await read_db([since = params.since, user = *user_id_](sqlite_database& db)
                                    { return read_changed_conversations(db, user, since); });
    if (!changes)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    co_return serialize_json_rpc_success(*changes, std::move(request.id), response);
}
