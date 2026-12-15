#ifndef CHAT_QT_SRC_FRIEND_REQUESTS_VIEW_HPP
#define CHAT_QT_SRC_FRIEND_REQUESTS_VIEW_HPP

#include <QHash>
#include <QScrollArea>

#include "friend_action.hpp"
#include "pending_request.hpp"

class QLabel;
class QVBoxLayout;
class avatar_cache;
class empty_state;
class request_row;

class friend_requests_view final : public QScrollArea
{
    Q_OBJECT

   public:
    friend_requests_view(avatar_cache& avatars, QWidget* parent);

    void set_requests(QList<pending_request> const& incoming, QList<pending_request> const& outgoing);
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
        bool incoming = false;
    };

    void fill(section& part, QList<pending_request> const& requests);
    request_row* row_for(pending_request const& request, bool incoming);
    void update_sections();

    avatar_cache& avatars_;
    QHash<qint64, request_row*> rows_;
    section incoming_;
    section outgoing_;
    empty_state* empty_ = nullptr;
    QString error_;
    bool available_ = true;
};

#endif
