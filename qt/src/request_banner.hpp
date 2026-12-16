#ifndef CHAT_QT_SRC_REQUEST_BANNER_HPP
#define CHAT_QT_SRC_REQUEST_BANNER_HPP

#include <QFrame>

#include "pending_request.hpp"

class QLabel;
class QPushButton;
class QVBoxLayout;
class avatar_cache;

class request_banner final : public QFrame
{
    Q_OBJECT

   public:
    request_banner(avatar_cache& avatars, QWidget* parent);

    void set_requests(QList<pending_request> const& incoming);
    void set_join_requests(qint64 count);
    void refresh_theme();

   signals:
    void details_requested(qint64 user, QString username);
    void join_requests_requested();

   private:
    QPushButton* make_request(pending_request const& request);
    void rebuild();
    void update_visibility();

    avatar_cache& avatars_;
    QList<pending_request> incoming_;
    QVBoxLayout* requests_ = nullptr;
    QPushButton* joins_ = nullptr;
    QLabel* joins_icon_ = nullptr;
    QLabel* joins_detail_ = nullptr;
    QLabel* joins_count_ = nullptr;
};

#endif
