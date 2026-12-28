#ifndef CHAT_QT_SRC_BLOCKED_USERS_DIALOG_HPP
#define CHAT_QT_SRC_BLOCKED_USERS_DIALOG_HPP

#include <QDialog>

class QLabel;
class QListView;
class QPushButton;
class blocked_users;
class chat_widget;
class empty_state;
class user_model;

class blocked_users_dialog final : public QDialog
{
   public:
    blocked_users_dialog(chat_widget& chat, QWidget* parent);

   private:
    void refresh();
    void update_actions();
    void unblock_selected();

    chat_widget& chat_;
    blocked_users& blocks_;
    user_model* model_ = nullptr;
    QListView* list_ = nullptr;
    empty_state* empty_ = nullptr;
    QLabel* status_ = nullptr;
    QPushButton* unblock_ = nullptr;
};

#endif
