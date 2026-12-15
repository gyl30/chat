#ifndef CHAT_QT_SRC_FRIEND_REQUEST_BANNER_HPP
#define CHAT_QT_SRC_FRIEND_REQUEST_BANNER_HPP

#include <QFrame>

#include "friend_request_data.hpp"

class QLabel;
class QPushButton;
class avatar_cache;
class friend_request_row;

class friend_request_banner final : public QFrame
{
    Q_OBJECT

   public:
    friend_request_banner(avatar_cache& avatars, QWidget* parent);

    void set_requests(QList<friend_request_data> const& incoming);
    void set_busy(qint64 user, bool busy);
    void set_connection_available(bool available);
    void resolve(qint64 user, friend_action action);
    void refresh_theme();

   signals:
    void action_requested(qint64 user, QString username, friend_action action);
    void details_requested(qint64 user, QString username);
    void chat_requested(qint64 user, QString username);
    void open_requested();

   private:
    void rebuild();

    avatar_cache& avatars_;
    QList<friend_request_data> incoming_;
    friend_request_row* row_ = nullptr;
    QPushButton* summary_ = nullptr;
    QLabel* summary_icon_ = nullptr;
    QLabel* summary_text_ = nullptr;
    QLabel* summary_arrow_ = nullptr;
    qint64 held_ = 0;
    bool available_ = true;
};

#endif
