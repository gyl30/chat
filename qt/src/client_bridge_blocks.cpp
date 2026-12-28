#include "client_bridge.hpp"
#include "sdk_conversion.hpp"

#include <utility>

void client_bridge::list_blocked_users()
{
    client_->list_blocked_users(deliver_latest(blocked_users_generation_,
                                               [this](auto result)
                                               {
                                                   QList<user_data> users;
                                                   if (result)
                                                   {
                                                       for (auto const& user : *result)
                                                       {
                                                           users.push_back(to_user_data(user));
                                                       }
                                                   }
                                                   emit blocked_users_received(std::move(users), error_text(result));
                                               }));
}

void client_bridge::set_user_blocked(qint64 user, bool blocked)
{
    auto finished = deliver([this, user, blocked](auto result) { emit user_block_finished(user, blocked, error_text(result)); });
    if (blocked)
    {
        client_->block_user(user, std::move(finished));
    }
    else
    {
        client_->unblock_user(user, std::move(finished));
    }
}
