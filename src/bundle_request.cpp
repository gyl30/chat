#include "bundle_store.hpp"
#include "chat_session.hpp"
#include "json_codec.hpp"

boost::capy::task<simdjson::error_code> chat_session::handle_bundle(json_rpc_request& request, std::string& response)
{
    bundle_query p;
    if (!request.params.read(p) || p.conversation <= 0 || p.message <= 0 || p.after.value_or(0) < 0)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto page = co_await read_db([&, user = *user_id_](sqlite_database& db) { return read_bundle(db, user, p); });
    if (!page)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*page)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Message unavailable", std::move(request.id), response);
    }
    co_return serialize_json_rpc_value(**page, std::move(request.id), response);
}
