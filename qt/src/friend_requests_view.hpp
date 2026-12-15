#ifndef CHAT_QT_SRC_FRIEND_REQUESTS_VIEW_HPP
#define CHAT_QT_SRC_FRIEND_REQUESTS_VIEW_HPP

#include <QHash>
#include <QScrollArea>

#include "friend_request_data.hpp"
#include "friend_request_row.hpp"

class QLabel;
class QVBoxLayout;
class avatar_cache;
class empty_state;

class friend_requests_view final : public QScrollArea
{
    Q_OBJECT

   public:
    friend_requests_view(avatar_cache& avatars, QWidget* parent);

    void set_requests(QList<friend_request_data> const& incoming, QList<friend_request_data> const& outgoing);
    void set_busy(qint64 user, bool busy);
    void set_connection_available(bool available);
    void resolve(qint64 user, friend_action action);
    void set_error(QString const& message);

   signals:
    void action_requested(qint64 user, QString username, friend_action action);
    void details_requested(qint64 user, QString username);
    void chat_requested(qint64 user, QString username);

   private:
    struct section
    {
        QLabel* heading = nullptr;
        QVBoxLayout* rows = nullptr;
        friend_request_row::direction way;
    };

    void fill(section& part, QList<friend_request_data> const& requests);
    friend_request_row* row_for(friend_request_data const& request, friend_request_row::direction way);
    void update_sections();

    avatar_cache& avatars_;
    QHash<qint64, friend_request_row*> rows_;
    section incoming_;
    section outgoing_;
    empty_state* empty_ = nullptr;
    QString error_;
    bool available_ = true;
};

#endif
