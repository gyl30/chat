#ifndef CHAT_QT_SRC_BLOCKED_USERS_HPP
#define CHAT_QT_SRC_BLOCKED_USERS_HPP

#include <QList>
#include <QObject>
#include <QSet>
#include <QString>

#include "user_data.hpp"

class client_bridge;

class blocked_users final : public QObject
{
    Q_OBJECT

   public:
    explicit blocked_users(QObject* parent = nullptr);

    void bind(client_bridge& client);
    void reset();
    void refresh();
    void request(qint64 user, bool blocked);

    bool contains(qint64 user) const;
    bool pending(qint64 user) const { return pending_.contains(user); }
    bool loaded() const { return loaded_; }
    QString const& error() const { return error_; }
    QList<user_data> const& users() const { return users_; }
    QSet<qint64> ids() const;

   signals:
    void changed();
    void action_finished(qint64 user, bool blocked, QString error);

   private:
    void set_users(QList<user_data> users, QString error);
    void apply(user_data const& user, bool blocked);
    void finish(qint64 user, bool blocked, QString error);

    client_bridge* client_ = nullptr;
    QList<user_data> users_;
    QSet<qint64> pending_;
    QString error_;
    bool loaded_ = false;
};

#endif
