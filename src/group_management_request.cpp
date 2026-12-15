#include <algorithm>
#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include <simdjson.h>
#include <chat/text.hpp>

#include "chat_session.hpp"
#include "database.hpp"
#include "conversation_store.hpp"
#include "timestamp.hpp"
#include "json_codec.hpp"

namespace
{
using group_result = std::expected<std::variant<bool, group_member_rejection>, sqlite_error>;

struct group_change
{
    std::int64_t conversation = 0;
    std::int64_t user = 0;
    std::int64_t pinned_message = 0;
    bool admin = false;
    std::int64_t mute_until = 0;
    std::string text;
    std::vector<std::int64_t> members;
};

struct rejection_text
{
    chat::rpc_error code;
    std::string_view message;
};

enum class departure
{
    kNone,
    kActor,
    kTarget,
};

struct group_operation
{
    std::string_view method;
    bool (*parse)(simdjson::ondemand::document& document, std::int64_t actor, group_change& change);
    group_result (*apply)(sqlite_database& db, std::int64_t actor, group_change const& change);
    rejection_text denied = {chat::rpc_error::kPermissionDenied, "Group permission denied"};
    rejection_text invalid_target = {chat::rpc_error::kInvalidParams,
                                     "Use leave_group to leave; ownership must be transferred to another administrator"};
    departure leaves = departure::kNone;
};

template <class TParams>
bool read_params(simdjson::ondemand::document& document, TParams& params)
{
    return !json_codec::read(document, params);
}

bool parse_conversation(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
    };
    params_type params;
    if (!read_params(document, params))
    {
        return false;
    }
    change.conversation = params.conversation;
    return true;
}

bool parse_group_mute(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::optional<bool> muted;
    };
    params_type params;
    if (!read_params(document, params) || !params.muted)
    {
        return false;
    }
    change.conversation = params.conversation;
    change.admin = *params.muted;
    return true;
}

bool parse_member_mute(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0, user = 0;
        std::optional<std::int64_t> seconds;
    };
    params_type params;
    if (!read_params(document, params) || params.user <= 0 || !params.seconds || *params.seconds < -1 || *params.seconds > 365 * 24 * 60 * 60)
    {
        return false;
    }
    change.conversation = params.conversation;
    change.user = params.user;
    change.mute_until = *params.seconds > 0 ? epoch_milliseconds() + *params.seconds * 1000 : *params.seconds;
    return true;
}

bool parse_admin(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::int64_t user = 0;
        bool admin = false;
    };
    params_type params;
    if (!read_params(document, params) || params.user <= 0)
    {
        return false;
    }
    change.conversation = params.conversation;
    change.user = params.user;
    change.admin = params.admin;
    return true;
}

bool parse_member(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::int64_t user = 0;
    };
    params_type params;
    if (!read_params(document, params) || params.user <= 0)
    {
        return false;
    }
    change.conversation = params.conversation;
    change.user = params.user;
    return true;
}

bool parse_pin(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::int64_t message = 0;
    };
    params_type params;
    if (!read_params(document, params) || params.message <= 0)
    {
        return false;
    }
    change.conversation = params.conversation;
    change.pinned_message = params.message;
    return true;
}

bool parse_rename(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::string title;
    };
    params_type params;
    if (!read_params(document, params) || !chat::valid_group_title(params.title))
    {
        return false;
    }
    change.conversation = params.conversation;
    change.text = std::move(params.title);
    return true;
}

template <std::ptrdiff_t kMaxCharacters>
bool parse_text(simdjson::ondemand::document& document, std::int64_t, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::optional<std::string> text;
    };
    params_type params;
    if (!read_params(document, params) || !params.text || params.text->size() > chat::kMaxGroupNoticeBytes ||
        params.text->find('\0') != std::string::npos)
    {
        return false;
    }
    if constexpr (kMaxCharacters > 0)
    {
        if (std::count_if(params.text->begin(), params.text->end(), [](unsigned char c) { return (c & 0xc0) != 0x80; }) > kMaxCharacters)
        {
            return false;
        }
    }
    change.conversation = params.conversation;
    if (!chat::text_is_blank(*params.text))
    {
        change.text = std::move(*params.text);
    }
    return true;
}

bool parse_invite(simdjson::ondemand::document& document, std::int64_t actor, group_change& change)
{
    struct params_type
    {
        std::int64_t conversation = 0;
        std::vector<std::int64_t> members;
    };
    params_type params;
    if (!read_params(document, params))
    {
        return false;
    }
    change.conversation = params.conversation;
    change.members = std::move(params.members);
    auto& members = change.members;
    std::sort(members.begin(), members.end());
    return !members.empty() && members.front() > 0 && std::adjacent_find(members.begin(), members.end()) == members.end() &&
           !std::binary_search(members.begin(), members.end(), actor);
}

group_result apply_member_action(sqlite_database& db, std::int64_t actor, group_change const& change, group_member_action action)
{
    return change_group_member(db, change.conversation, actor, action, change.user);
}

group_result apply_text(sqlite_database& db, std::int64_t actor, group_change const& change, group_text_field field)
{
    return set_group_text(db, change.conversation, actor, field, change.text);
}

constexpr group_operation kOperations[] = {
    {"set_group_mute",
     parse_group_mute,
     [](auto& db, auto actor, auto const& change)
     { return set_group_speech(db, change.conversation, actor, change.user, change.mute_until, change.admin); }},
    {"set_group_member_mute",
     parse_member_mute,
     [](auto& db, auto actor, auto const& change)
     { return set_group_speech(db, change.conversation, actor, change.user, change.mute_until, change.admin); }},
    {"set_group_admin",
     parse_admin,
     [](auto& db, auto actor, auto const& change)
     { return apply_member_action(db, actor, change, change.admin ? group_member_action::kPromote : group_member_action::kDemote); },
     {chat::rpc_error::kPermissionDenied, "Group permission denied"},
     {chat::rpc_error::kInvalidParams, "The owner cannot be an administrator"}},
    {"transfer_group_owner",
     parse_member,
     [](auto& db, auto actor, auto const& change) { return apply_member_action(db, actor, change, group_member_action::kTransfer); }},
    {"remove_group_member",
     parse_member,
     [](auto& db, auto actor, auto const& change) { return apply_member_action(db, actor, change, group_member_action::kRemove); },
     {chat::rpc_error::kPermissionDenied, "Group permission denied"},
     {chat::rpc_error::kInvalidParams, "Use leave_group to leave; ownership must be transferred to another administrator"},
     departure::kTarget},
    {"leave_group",
     parse_conversation,
     [](auto& db, auto actor, auto const& change) { return apply_member_action(db, actor, change, group_member_action::kLeave); },
     {chat::rpc_error::kPermissionDenied, "The owner cannot leave without transferring ownership"},
     {chat::rpc_error::kInvalidParams, "Use leave_group to leave; ownership must be transferred to another administrator"},
     departure::kActor},
    {"pin_group_message",
     parse_pin,
     [](auto& db, auto actor, auto const& change) { return set_group_pin(db, change.conversation, actor, std::optional(change.pinned_message)); },
     {chat::rpc_error::kPermissionDenied, "Group permission denied"},
     {chat::rpc_error::kMessageUnavailable, "Message unavailable"}},
    {"unpin_group_message",
     parse_conversation,
     [](auto& db, auto actor, auto const& change) { return set_group_pin(db, change.conversation, actor, std::nullopt); }},
    {"rename_group", parse_rename, [](auto& db, auto actor, auto const& change) { return apply_text(db, actor, change, group_text_field::kTitle); }},
    {"set_group_announcement",
     parse_text<0>,
     [](auto& db, auto actor, auto const& change) { return apply_text(db, actor, change, group_text_field::kAnnouncement); }},
    {"dissolve_group", parse_conversation, nullptr},
    {"set_group_description",
     parse_text<256>,
     [](auto& db, auto actor, auto const& change) { return apply_text(db, actor, change, group_text_field::kDescription); }},
    {"invite_group_members",
     parse_invite,
     [](auto& db, auto actor, auto const& change) { return invite_group_members(db, change.conversation, actor, change.members); }},
};

simdjson::error_code serialize_group_rejection(group_member_rejection rejected,
                                               group_operation const& operation,
                                               json_rpc_request& request,
                                               std::string& response)
{
    rejection_text text{chat::rpc_error::kServerError, "Server error"};
    switch (rejected)
    {
        case group_member_rejection::kUnavailable:
            text = {chat::rpc_error::kConversationUnavailable, "Group unavailable"};
            break;
        case group_member_rejection::kPermissionDenied:
            text = operation.denied;
            break;
        case group_member_rejection::kInvalidTarget:
            text = operation.invalid_target;
            break;
        case group_member_rejection::kMemberNotFound:
            text = {chat::rpc_error::kUserUnavailable, "Member unavailable"};
            break;
        case group_member_rejection::kContactRequired:
            text = {chat::rpc_error::kUserUnavailable, "Invitees must be your contacts"};
            break;
        case group_member_rejection::kAdminLimit:
            text = {chat::rpc_error::kAdministratorLimit, "At most three administrators are allowed"};
            break;
    }
    return serialize_json_rpc_error(text.code, text.message, std::move(request.id), response);
}

std::optional<group_change> parse_operation(group_operation const& operation, json_rpc_request& request, std::int64_t actor)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        return std::nullopt;
    }
    group_change change;
    if (!operation.parse(document, actor, change) || !document.at_end() || change.conversation <= 0)
    {
        return std::nullopt;
    }
    return change;
}
}

boost::capy::task<simdjson::error_code> chat_session::handle_group_management(json_rpc_request& request, std::string& response)
{
    auto const operation = std::ranges::find(kOperations, request.method, &group_operation::method);
    auto const change = operation == std::ranges::end(kOperations) ? std::nullopt : parse_operation(*operation, request, *user_id_);
    if (!change)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (!operation->apply)
    {
        auto result = co_await run_db([&, actor = *user_id_](sqlite_database& db) { return dissolve_group(db, change->conversation, actor); });
        if (!result)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (auto const* rejected = std::get_if<group_member_rejection>(&*result))
        {
            co_return serialize_group_rejection(*rejected, *operation, request, response);
        }
        auto const& former = std::get<std::vector<std::int64_t>>(*result);
        auto const event =
            R"({"jsonrpc":"2.0","method":"conversation","params":{"conversation":)" + std::to_string(change->conversation) + R"(,"removed":true}})";
        for (auto user : former)
        {
            publish_to_user(user, event);
        }
        co_return serialize_json_rpc_success(former.empty() ? "{\"changed\":false}" : "{\"changed\":true}", std::move(request.id), response);
    }
    auto changed = co_await run_db([&, actor = *user_id_](sqlite_database& db) { return operation->apply(db, actor, *change); });
    if (!changed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (auto const* rejected = std::get_if<group_member_rejection>(&*changed))
    {
        co_return serialize_group_rejection(*rejected, *operation, request, response);
    }
    bool const updated = std::get<bool>(*changed);
    if (updated)
    {
        std::string notification = R"({"jsonrpc":"2.0","method":"conversation","params":{"conversation":)" + std::to_string(change->conversation);
        if (operation->leaves != departure::kNone)
        {
            publish_to_user(operation->leaves == departure::kActor ? *user_id_ : change->user, notification + R"(,"removed":true}})");
        }
        co_await publish_conversation(change->conversation, notification + "}}");
    }
    co_return serialize_json_rpc_success(updated ? "{\"changed\":true}" : "{\"changed\":false}", std::move(request.id), response);
}
