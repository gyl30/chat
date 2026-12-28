#ifndef CHAT_QT_SRC_PROFILE_DIALOG_HPP
#define CHAT_QT_SRC_PROFILE_DIALOG_HPP

#include <QDialog>
#include <QString>
#include <chat/client.hpp>

class QLabel;
class QPushButton;
class QToolButton;
class QVBoxLayout;
class avatar_cache;
class chat_widget;
class client_bridge;
class contacts_panel;
class conversation_model;

class toast;

class profile_dialog final : public QDialog
{
    Q_OBJECT

   public:
    profile_dialog(chat_widget& chat, client_bridge* client, qint64 user, QString const& username, QWidget* parent);

   signals:
    void chat_requested(qint64 user, QString username);
    void profile_requested(qint64 user);
    void profile_edit_requested(QString nickname, QString signature);
    void contact_remove_requested(qint64 user);
    void profile_bookmarks_requested(QWidget* parent);
    void chat_history_requested(qint64 conversation, QString title, int category);
    void notification_level_requested(qint64 conversation, chat::notification_level level, qint64 until);

   private:
    void setup_friendship(QVBoxLayout* info_layout, QLabel* relationship, QToolButton* message_button, qint64 user, QString const& username);
    void setup_avatar(QVBoxLayout* info_layout, QToolButton* change, qint64 user);
    QPushButton* setup_block(QWidget* parent, qint64 user, QString const& username);

    chat_widget& chat_;
    client_bridge* client_;
    avatar_cache& avatars_;
    contacts_panel* contacts_;
    conversation_model* conversations_;
    qint64 self_user_;
    toast* toast_ = nullptr;
    bool close_on_success_ = false;
};

#endif
