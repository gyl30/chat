#ifndef CHAT_QT_SRC_REQUEST_BANNER_HPP
#define CHAT_QT_SRC_REQUEST_BANNER_HPP

#include <QFrame>

#include "friend_action.hpp"
#include "pending_request.hpp"

class QLabel;
class QPushButton;
class avatar_cache;
class request_row;

class request_banner final : public QFrame
{
    Q_OBJECT

   public:
    request_banner(avatar_cache& avatars, QWidget* parent);

    void set_requests(QList<pending_request> const& incoming);
    void set_join_requests(qint64 count);
    void set_busy(qint64 user, bool busy);
    void set_connection_available(bool available);
    void resolve(qint64 user, friend_action action);
    void refresh_theme();

   signals:
    void action_requested(qint64 user, QString username, friend_action action);
    void details_requested(qint64 user, QString username);
    void chat_requested(qint64 user, QString username);
    void open_requested();
    void join_requests_requested();

   private:
    struct summary
    {
        QPushButton* button = nullptr;
        QLabel* icon = nullptr;
        QLabel* text = nullptr;
        QLabel* arrow = nullptr;
    };

    summary make_summary(QString const& name);
    void rebuild();
    void update_visibility();

    avatar_cache& avatars_;
    QList<pending_request> incoming_;
    request_row* row_ = nullptr;
    summary friends_;
    summary joins_;
    qint64 join_count_ = 0;
    qint64 held_ = 0;
    bool available_ = true;
};

#endif
