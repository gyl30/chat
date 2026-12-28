#include <cstdint>
#include <string>
#include <utility>

#include <chat/text.hpp>

#include "account_store.hpp"
#include "chat_session.hpp"
#include "conversation_store.hpp"
#include "password_hash.hpp"
#include "timestamp.hpp"
#include "user_store.hpp"

namespace
{
struct delete_account_params
{
    std::string password;
};

struct user_event
{
    std::int64_t user = 0;
};

struct avatar_event
{
    std::int64_t user = 0, avatar_revision = 0;
    bool has_avatar = false;
};
}

boost::capy::task<simdjson::error_code> chat_session::handle_delete_account(json_rpc_request& request, std::string& response)
{
    auto incorrect = [&]
    {
        return serialize_json_rpc_error(chat::rpc_error::kCurrentPasswordIncorrect, "Current password is incorrect", std::move(request.id), response);
    };
    delete_account_params params;
    if (!request.params.read(params) || !chat::valid_password(params.password))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto account = co_await read_db([this](sqlite_database& db) { return find_account(db, username_); });
    if (!account || !*account)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    auto const& hash = (*account)->password_hash;
    auto matches = co_await passwords_.run([&] { return check_password(params.password, hash); }, password_queue_error);
    if (!matches)
    {
        co_return password_failure(matches.error(), request, response);
    }
    if (!*matches)
    {
        co_return incorrect();
    }
    auto deleted = co_await run_db([&, user = *user_id_](sqlite_database& db) { return delete_account(db, user, hash, epoch_milliseconds()); });
    if (!deleted)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*deleted)
    {
        co_return incorrect();
    }
    co_await publish_account_deletion(**deleted);
    co_return serialize_json_rpc_field("deleted", true, std::move(request.id), response);
}

boost::capy::task<void> chat_session::publish_account_deletion(account_deletion const& deletion)
{
    auto const user = *user_id_;
    if (std::string json; !json_rpc_notification("friendship", json_rpc_no_params{}).get(json))
    {
        for (auto peer : deletion.friendship_peers)
        {
            publish_to_user(peer, json);
        }
    }
    if (std::string json; !json_rpc_notification("profile_changed", user_event{user}).get(json))
    {
        for (auto peer : deletion.profile_audience)
        {
            publish_to_user(peer, json);
        }
    }
    if (deletion.cleared_avatar)
    {
        avatar_event const event{user, deletion.cleared_avatar->revision, deletion.cleared_avatar->present};
        if (std::string json; !json_rpc_notification("avatar", event).get(json))
        {
            for (auto peer : deletion.profile_audience)
            {
                publish_to_user(peer, json);
            }
        }
    }
    for (auto const& removed : deletion.removals)
    {
        publish_conversation_removed(removed.conversation, removed.recipients);
    }
    for (auto group : deletion.changed_groups)
    {
        co_await publish_conversation_changed(group);
    }
    publish_login_changes(deletion.revoked_logins);
}
