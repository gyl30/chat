#ifndef CHAT_CLIENT_INCLUDE_CHAT_CONVERSATION_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_CONVERSATION_HPP

#include <cstdint>
#include <string>
#include <optional>
#include <string_view>
#include <vector>

#include "message.hpp"
#include "member.hpp"
#include "user.hpp"

namespace chat
{

enum class notification_level
{
    kAll,
    kMentions,
    kMuted
};

struct conversation_draft
{
    static constexpr std::string_view kDefaultedFields[] = {"reply_to", "markdown", "mention_all"};
    std::int64_t conversation = 0;
    std::string text;
    std::int64_t reply_to = 0;
    bool markdown = false;
    bool mention_all = false;
    std::int64_t edited = 0;
};

struct conversation_view_event
{
    std::int64_t conversation;
    std::string action;
    std::optional<std::int64_t> through{};
    std::optional<std::int64_t> level{};
    std::optional<std::int64_t> until{};
};

enum class conversation_kind
{
    kDirect,
    kGroup,
    kChannel
};

struct channel_info
{
    std::int64_t conversation;
    std::string title;
    std::int64_t owner;
    std::uint64_t subscriber_count;
    bool subscribed;
    static constexpr std::string_view kDefaultedFields[] = {"owner_username"};
    std::string owner_username{};
};

struct agent_entry
{
    std::int64_t bot_id, conversation;
    std::string name;
    std::int64_t seen;
    bool online;
    std::int64_t task;
    std::string session, phase;
};

struct bot_info
{
    std::int64_t id;
    std::int64_t conversation;
    std::string name;
    std::string description;
    bool can_receive;
    bool can_upload;
    bool active;
};

struct bot_binding
{
    std::int64_t conversation;
    std::string alias;
    bool can_receive, can_send, can_upload;
    std::int64_t visible_after;
};

struct bot_target
{
    std::int64_t conversation;
    std::string title;
    bool channel;
};

struct bot_bindings
{
    std::vector<bot_binding> bindings;
    std::vector<bot_target> targets;
};

struct bot_credentials
{
    bot_info bot;
    std::string token;
};

struct publish_key
{
    std::int64_t key_id;
    std::string name;
    std::int64_t created_at;
    std::int64_t last_used_at;
};

struct publish_keys
{
    std::vector<publish_key> keys;
};

struct channels_result
{
    std::vector<channel_info> channels;
    std::int64_t next;
};

struct conversation
{
    std::int64_t id = 0;
    std::int64_t folder = 0;
    conversation_kind kind = conversation_kind::kDirect;
    std::int64_t user = 0;
    std::string username;
    std::string remark;
    std::string nickname;
    std::uint64_t member_count = 0;
    message last;
    std::int64_t activity = 0;
    std::uint64_t unread = 0;
    avatar_state avatar;
    chat::notification_level notification_level = chat::notification_level::kAll;
    std::int64_t mute_until = 0;
    bool hidden = false;
    std::int64_t join_requests = 0;
    bool marked_unread = false;
    bool unread_mention = false;
    bool pinned = false;
    std::optional<quoted_message> pinned_message;
    std::string announcement;
    std::string description;
    bool join_approval = false;
    member_role speech_role = member_role::kMember;
    bool group_muted = false;
    std::int64_t speech_until = 0;
    std::int64_t clock_delta = 0;
};

struct conversation_folder
{
    std::int64_t id;
    std::string name;
};

struct conversation_update
{
    std::int64_t user = 0;
    bool complete = false;
    bool replaced = false;
    std::optional<std::vector<conversation_folder>> folders{};
    std::vector<conversation> conversations{};
    std::vector<std::int64_t> removed{};
    std::vector<chat::user> people{};
};

enum class group_join_state
{
    kJoined,
    kMember,
    kPending
};

struct group_join_result
{
    std::int64_t conversation = 0;
    std::string title;
    std::uint64_t member_count = 0;
    group_join_state state = group_join_state::kMember;
};

struct group_management
{
    static constexpr std::string_view kDefaultedFields[] = {"user", "token", "seconds", "max_uses", "before"};
    std::int64_t conversation = 0;
    std::string action;
    std::int64_t user = 0;
    std::string token;
    std::int64_t seconds = 0;
    std::int64_t max_uses = 0;
    std::int64_t before = 0;
};

struct limited_group_invite
{
    std::string token;
    std::int64_t expires_at, max_uses, uses;
};

struct group_ban
{
    std::int64_t user;
    std::string username;
};

struct group_audit_event
{
    std::int64_t actor;
    std::string action;
    std::int64_t target, created_at;
};

struct group_governance
{
    std::string issued;
    bool changed = false;
    std::vector<limited_group_invite> invites;
    std::vector<group_ban> bans;
    std::optional<std::int64_t> next;
    std::vector<group_audit_event> events;
};

struct group_join_request
{
    user applicant;
    std::int64_t created_at = 0;
};

struct group_join_requests_result
{
    std::vector<group_join_request> requests;
    std::optional<std::int64_t> next;
};

enum class group_join_request_state
{
    kPending,
    kAccepted,
    kRejected
};

struct group_join_request_event
{
    std::int64_t conversation = 0;
    std::int64_t user = 0;
    group_join_request_state state = group_join_request_state::kPending;
};

}

#endif
