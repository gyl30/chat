#ifndef CHAT_QT_SRC_LOGIN_SESSIONS_DIALOG_HPP
#define CHAT_QT_SRC_LOGIN_SESSIONS_DIALOG_HPP

#include <QDialog>
#include <QPoint>
#include <vector>

#include <chat/client.hpp>

class client_bridge;
class QLabel;
class QLineEdit;
class QPushButton;
class QVBoxLayout;
class QListWidget;
class QListWidgetItem;

class login_sessions_dialog final : public QDialog
{
   public:
    explicit login_sessions_dialog(client_bridge& client, QWidget* parent);

   private:
    QPushButton* make_button(QString title, QString name);
    void build_device_list(QVBoxLayout& layout);
    void build_password_dialog();
    void connect_session_events();
    void show_device_menu(QPoint position);
    void show_sessions(quint64 request, std::vector<chat::login_session> sessions, QString const& error);
    void finish_management(QString const& message, bool success);
    void revoke_others();
    void submit_password();
    void refresh();
    void begin_action();
    void update_actions();
    void revoke(QListWidgetItem const& item);

    client_bridge& client_;
    QListWidget* sessions_;
    QLabel* status_;
    QDialog* password_dialog_;
    QLabel* password_status_;
    QPushButton* password_entry_;
    QPushButton* revoke_others_;
    QPushButton* change_password_;
    QPushButton* delete_account_;
    QLineEdit* current_password_;
    QLineEdit* new_password_;
    QLineEdit* repeat_password_;
    quint64 request_ = 0;
    bool pending_ = false;
};

#endif
