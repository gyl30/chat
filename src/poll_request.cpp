#include "poll_store.hpp"
#include "chat_session.hpp"
#include "json_codec.hpp"
#include <variant>

boost::capy::task<simdjson::error_code> chat_session::handle_poll(json_rpc_request& request, std::string& response)
{
    auto invalid = [&] { return serialize_json_rpc_invalid_params(std::move(request.id), response); };
    bool const voters = request.method == "get_poll_voters";
    poll_query p;
    if (!request.params.read(p) || p.conversation <= 0 || p.message <= 0 || p.choice.has_value() != voters ||
        p.choices.has_value() != (request.method == "vote_poll") || p.choices.value_or(0) < 0 || p.after.value_or(0) < 0 || (p.after && !voters) ||
        p.choice.value_or(0) < 0 || (voters && *p.choice == 0))
    {
        co_return invalid();
    }
    auto const operation = voters                           ? poll_operation::kListVoters
                           : request.method == "vote_poll"  ? poll_operation::kVote
                           : request.method == "close_poll" ? poll_operation::kClose
                                                            : poll_operation::kRead;
    auto result = co_await run_db([&, user = *user_id_](sqlite_database& db) { return access_poll(db, user, p, operation); });
    if (!result)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto* r = std::get_if<poll_rejection>(&*result))
    {
        if (*r == poll_rejection::kBadChoice)
        {
            co_return invalid();
        }
        if (*r == poll_rejection::kUnavailable)
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kMessageUnavailable, "Poll unavailable", std::move(request.id), response);
        }
        co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied,
                                           *r == poll_rejection::kClosed ? "Poll closed" : "Group permission denied",
                                           std::move(request.id),
                                           response);
    }
    if (auto* page = std::get_if<chat::poll_voters>(&*result))
    {
        co_return serialize_json_rpc_value(*page, std::move(request.id), response);
    }
    auto& poll = std::get<poll_change>(*result);
    if (poll.changed)
    {
        struct event
        {
            std::string_view jsonrpc, method;
            chat::poll_update params;
        };
        for (auto [user, choice] : poll.recipients)
        {
            auto sessions = users_.sessions(user);
            if (sessions.empty())
            {
                continue;
            }
            event notification{"2.0", "poll_updated", {p.conversation, p.message, poll.state.summary}};
            project_ballot(notification.params.summary, choice);
            std::string json;
            if (auto err = json_codec::to_string(notification).get(json))
            {
                co_return err;
            }
            for (auto* session : sessions)
            {
                if (session != this)
                {
                    session->enqueue_message(json);
                }
            }
        }
    }
    project_ballot(poll.state.summary, poll.state.summary.selection);
    co_return serialize_json_rpc_value(poll.state, std::move(request.id), response);
}
