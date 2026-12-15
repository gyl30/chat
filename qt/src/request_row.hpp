#ifndef CHAT_QT_SRC_REQUEST_ROW_HPP
#define CHAT_QT_SRC_REQUEST_ROW_HPP

#include <QFrame>
#include <QPixmap>

#include "pending_request.hpp"

class QLabel;
class QPushButton;

struct request_choice
{
    int id = 0;
    QString text;
    QString name;
    QString outcome;
    bool primary = false;
};

class request_row final : public QFrame
{
    Q_OBJECT

   public:
    request_row(pending_request request, QList<request_choice> const& choices, QWidget* parent);

    qint64 user() const { return request_.user.id; }
    QString const& username() const { return request_.user.username; }
    bool resolved() const { return resolved_; }
    void set_request(pending_request request);
    void set_note(QString note);
    void set_follow_up(int after, QString const& text, QString const& name);
    void set_avatar(QPixmap const& image);
    void set_busy(bool busy);
    void set_available(bool available);
    void resolve(int choice);

   signals:
    void chosen(int choice);
    void details_requested();
    void follow_up_requested();

   protected:
    void mouseReleaseEvent(QMouseEvent* event) override;

   private:
    QPushButton* make_button(QString const& text, QString const& name, bool primary);
    void update_detail();
    void update_buttons();

    pending_request request_;
    QList<request_choice> choices_;
    QString note_;
    QPixmap image_;
    int follow_up_after_ = -1;
    bool busy_ = false;
    bool available_ = true;
    bool resolved_ = false;
    QLabel* avatar_ = nullptr;
    QLabel* name_ = nullptr;
    QLabel* detail_ = nullptr;
    QLabel* outcome_ = nullptr;
    QList<QPushButton*> actions_;
    QPushButton* follow_up_ = nullptr;
};

#endif
