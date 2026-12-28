#include "chat_session.hpp"
#include <chat/text.hpp>
#include "user_store.hpp"
#include "json_codec.hpp"
#include <chat/user.hpp>

namespace
{
struct profile_target
{
    std::int64_t user = 0;
};
struct profile_edit
{
    std::optional<std::string> nickname, signature;
};
}
boost::capy::task<simdjson::error_code> chat_session::handle_user_profile(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document doc;
    if (!request.params.present || parser.iterate(request.params.json).get(doc))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (request.method == "get_user_profile")
    {
        profile_target target;
        if (json_codec::read(doc, target) || !doc.at_end() || target.user <= 0)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        auto profile = co_await read_db([&, viewer = *user_id_](sqlite_database& db) { return read_user_profile(db, target.user, viewer); });
        if (!profile)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!*profile)
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "User unavailable", std::move(request.id), response);
        }
        co_return serialize_json_rpc_value(**profile, std::move(request.id), response);
    }
    profile_edit edit;
    if (json_codec::read(doc, edit) || !doc.at_end() || !edit.nickname || !edit.signature || !chat::valid_nickname(*edit.nickname) ||
        edit.signature->find('\0') != std::string::npos)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto result =
        co_await run_db([&, user = *user_id_](sqlite_database& db) { return write_user_profile(db, user, *edit.nickname, *edit.signature); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*result)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    struct profile_event
    {
        std::int64_t user = 0;
    };
    std::string event;
    if (json_rpc_notification("profile_changed", profile_event{*user_id_}).get(event))
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    publish_to_user(*user_id_, event);
    auto audience = co_await read_db([user = *user_id_](sqlite_database& db) { return read_avatar_recipients(db, user); });
    if (audience)
    {
        for (auto peer : *audience)
        {
            publish_to_user(peer, event);
        }
    }
    co_return serialize_json_rpc_field("changed", true, std::move(request.id), response);
}
