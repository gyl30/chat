#ifndef CHAT_SRC_ACCOUNT_STORE_HPP
#define CHAT_SRC_ACCOUNT_STORE_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <string_view>
#include <vector>

#include <chat/avatar.hpp>

#include "sqlite_database.hpp"

inline constexpr std::string_view kDeletedAccountNickname = "已注销用户";

struct account_deletion
{
    std::vector<std::int64_t> revoked_logins;
    std::vector<std::int64_t> profile_audience;
    std::vector<std::int64_t> friendship_peers;
    struct removal
    {
        std::int64_t conversation;
        std::vector<std::int64_t> recipients;
    };
    std::vector<removal> removals;
    std::vector<std::int64_t> changed_groups;
    std::optional<chat::avatar_state> cleared_avatar;
};

std::expected<std::optional<account_deletion>, sqlite_error> delete_account(sqlite_database& db,
                                                                            std::int64_t user,
                                                                            std::string_view password_hash,
                                                                            std::int64_t now);

#endif
