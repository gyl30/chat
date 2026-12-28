#ifndef CHAT_SRC_CONVERSATION_STORE_HPP
#define CHAT_SRC_CONVERSATION_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <span>
#include <utility>
#include <string_view>
#include <variant>
#include <vector>

#include <chat/conversation.hpp>
#include <chat/member.hpp>
#include "sqlite_database.hpp"

enum class direct_rejection
{
    kContactRequired,
    kAccountDeleted
};
std::expected<std::variant<std::int64_t, direct_rejection>, sqlite_error> open_direct(sqlite_database& db, std::int64_t user, std::int64_t peer);


std::expected<std::string, sqlite_error> read_conversation_list(sqlite_database& db,
                                                                std::int64_t user,
                                                                std::optional<chat::conversation_cursor> before,
                                                                bool include_hidden);

std::expected<std::vector<chat::conversation_member>, sqlite_error> read_conversation_members(sqlite_database& db,
                                                                                              std::int64_t conversation,
                                                                                              std::int64_t actor);

enum class send_access
{
    kUnavailable,
    kAllowed,
    kMuted,
    kPeerBlocked,
    kBlockedByPeer,
    kAccountDeleted
};
using conversation_audience = std::vector<std::pair<std::int64_t, bool>>;
std::expected<conversation_audience, sqlite_error> read_conversation_audience(
    sqlite_database& db, std::int64_t conversation, std::int64_t excluded_user, std::int64_t message, std::int64_t quoted_message);

std::expected<send_access, sqlite_error> can_send_to_conversation(sqlite_database& db, std::int64_t conversation, std::int64_t actor);

enum class group_member_action
{
    kPromote,
    kDemote,
    kTransfer,
    kRemove,
    kLeave
};
enum class group_member_rejection
{
    kUnavailable,
    kPermissionDenied,
    kInvalidTarget,
    kMemberNotFound,
    kAdminLimit,
    kContactRequired,
    kPeerBlocked,
    kBlockedByPeer,
    kAccountDeleted
};

std::expected<std::variant<std::int64_t, group_member_rejection>, sqlite_error> create_group(sqlite_database& db,
                                                                                             std::int64_t owner,
                                                                                             std::string_view title,
                                                                                             std::span<std::int64_t const> members);

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_speech(
    sqlite_database& db, std::int64_t group, std::int64_t actor, std::int64_t user, std::int64_t until, bool mute_all);
std::expected<std::variant<std::vector<std::int64_t>, group_member_rejection>, sqlite_error> dissolve_group(sqlite_database& db,
                                                                                                            std::int64_t group,
                                                                                                            std::int64_t actor);

sqlite_error transfer_group_ownership(sqlite_database& db, std::int64_t group, std::int64_t owner, std::int64_t successor);
sqlite_error remove_group_membership(sqlite_database& db, std::int64_t group, std::int64_t user);
std::expected<std::vector<std::int64_t>, sqlite_error> erase_group(sqlite_database& db, std::int64_t group, std::int64_t owner);

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> invite_group_members(sqlite_database& db,
                                                                                             std::int64_t group,
                                                                                             std::int64_t actor,
                                                                                             std::span<std::int64_t const> invitees);

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> change_group_member(
    sqlite_database& db, std::int64_t group, std::int64_t actor, group_member_action action, std::int64_t target);

std::expected<std::optional<chat::member_role>, sqlite_error> read_group_role(sqlite_database& db, std::int64_t group, std::int64_t actor);

std::expected<std::optional<group_member_rejection>, sqlite_error> check_group_manager(sqlite_database& db, std::int64_t group, std::int64_t actor);

enum class group_text_field
{
    kTitle,
    kAnnouncement,
    kDescription
};
std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_text(
    sqlite_database& db, std::int64_t group, std::int64_t actor, group_text_field field, std::string_view text);

std::expected<std::variant<bool, group_member_rejection>, sqlite_error> set_group_pin(sqlite_database& db,
                                                                                      std::int64_t group,
                                                                                      std::int64_t actor,
                                                                                      std::optional<std::int64_t> message);

#endif
