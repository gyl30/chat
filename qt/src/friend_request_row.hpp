#ifndef CHAT_QT_SRC_FRIEND_REQUEST_ROW_HPP
#define CHAT_QT_SRC_FRIEND_REQUEST_ROW_HPP

#include <QFrame>
#include <QPixmap>

#include "friend_request_data.hpp"

class QLabel;
class QPushButton;

class friend_request_row final : public QFrame
{
    Q_OBJECT

   public:
    enum class direction
    {
        kIncoming,
        kOutgoing,
    };

    friend_request_row(friend_request_data request, direction way, QWidget* parent);

    qint64 user() const { return request_.user.id; }
    QString const& username() const { return request_.user.username; }
    bool resolved() const { return resolved_; }
    void set_request(friend_request_data request);
    void set_avatar(QPixmap const& image);
    void set_busy(bool busy);
    void set_available(bool available);
    void resolve(friend_action action);

   signals:
    void action_requested(friend_action action);
    void details_requested();
    void chat_requested();

   protected:
    void mouseReleaseEvent(QMouseEvent* event) override;

   private:
    QPushButton* make_button(QString const& text, QString const& name, bool primary);
    void update_buttons();

    friend_request_data request_;
    direction way_;
    QPixmap image_;
    bool busy_ = false;
    bool available_ = true;
    bool resolved_ = false;
    QLabel* avatar_ = nullptr;
    QLabel* name_ = nullptr;
    QLabel* detail_ = nullptr;
    QLabel* outcome_ = nullptr;
    QList<QPushButton*> actions_;
    QPushButton* chat_ = nullptr;
};

#endif
