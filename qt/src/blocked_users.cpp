#include "blocked_users.hpp"

#include <algorithm>
#include <utility>

#include "client_bridge.hpp"

blocked_users::blocked_users(QObject* parent) : QObject(parent) {}

void blocked_users::bind(client_bridge& client)
{
    client_ = &client;
    connect(&client, &client_bridge::blocked_users_received, this, &blocked_users::set_users);
    connect(&client, &client_bridge::blocks_changed, this, &blocked_users::apply);
    connect(&client, &client_bridge::user_block_finished, this, &blocked_users::finish);
}

void blocked_users::reset()
{
    users_.clear();
    pending_.clear();
    error_.clear();
    loaded_ = false;
    emit changed();
}

void blocked_users::refresh()
{
    if (client_)
    {
        client_->list_blocked_users();
    }
}

void blocked_users::request(qint64 user, bool blocked)
{
    if (!client_ || pending_.contains(user) || contains(user) == blocked)
    {
        return;
    }
    pending_.insert(user);
    emit changed();
    client_->set_user_blocked(user, blocked);
}

bool blocked_users::contains(qint64 user) const
{
    return std::ranges::any_of(users_, [user](auto const& item) { return item.id == user; });
}

QSet<qint64> blocked_users::ids() const
{
    QSet<qint64> result;
    for (auto const& user : users_)
    {
        result.insert(user.id);
    }
    return result;
}

void blocked_users::set_users(QList<user_data> users, QString error)
{
    error_ = std::move(error);
    if (error_.isEmpty())
    {
        users_ = std::move(users);
        loaded_ = true;
    }
    emit changed();
}

void blocked_users::apply(user_data const& user, bool blocked)
{
    auto const found = std::ranges::find(users_, user.id, &user_data::id);
    if (blocked && found == users_.end())
    {
        users_.prepend(user);
    }
    else if (!blocked && found != users_.end())
    {
        users_.erase(found);
    }
    else
    {
        return;
    }
    emit changed();
}

void blocked_users::finish(qint64 user, bool blocked, QString error)
{
    pending_.remove(user);
    if (error.isEmpty())
    {
        refresh();
    }
    emit changed();
    emit action_finished(user, blocked, std::move(error));
}
