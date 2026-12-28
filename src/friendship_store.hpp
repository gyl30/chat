#ifndef CHAT_SRC_FRIENDSHIP_STORE_HPP
#define CHAT_SRC_FRIENDSHIP_STORE_HPP

#include <cstdint>
#include <expected>
#include <variant>
#include <string_view>
#include <vector>

#include <chat/friendship.hpp>

#include "sqlite_database.hpp"

enum class friendship_action
{
    kRequest,
    kAccept,
    kReject,
    kRemove
};
enum class friendship_rejection
{
    kUserNotFound,
    kAlreadyFriends,
    kNoIncomingRequest,
    kPeerBlocked,
    kBlockedByPeer,
    kAccountDeleted
};

struct friendship_change
{
    chat::friendship_result result;
    chat::friendship_state previous;
    std::int64_t direct_conversation;
};

std::expected<std::variant<friendship_change, friendship_rejection>, sqlite_error> change_friendship(sqlite_database& db,
                                                                                                     std::int64_t caller,
                                                                                                     std::int64_t peer,
                                                                                                     friendship_action action);

std::expected<chat::friend_requests_result, sqlite_error> read_friend_requests(sqlite_database& db, std::int64_t user);
std::expected<std::string, sqlite_error> read_contacts(sqlite_database& db, std::int64_t user);

std::expected<bool, sqlite_error> set_friend_remark(sqlite_database& db, std::int64_t owner, std::int64_t contact, std::string_view remark);
std::expected<bool, sqlite_error> move_friend(sqlite_database& db, std::int64_t owner, std::int64_t contact, std::string_view group);
std::expected<bool, sqlite_error> create_friend_group(sqlite_database& db, std::int64_t owner, std::string_view name);
std::expected<bool, sqlite_error> rename_friend_group(sqlite_database& db, std::int64_t owner, std::string_view group, std::string_view name);
std::expected<bool, sqlite_error> delete_friend_group(sqlite_database& db, std::int64_t owner, std::string_view group);

#endif
