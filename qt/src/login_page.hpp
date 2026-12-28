#ifndef CHAT_QT_SRC_LOGIN_PAGE_HPP
#define CHAT_QT_SRC_LOGIN_PAGE_HPP

#include <QStringList>
#include <QWidget>

class QAction;
class QLabel;
class QLineEdit;
class QPushButton;
class QToolButton;
class QVBoxLayout;
class feedback_label;

class login_page final : public QWidget
{
    Q_OBJECT

   public:
    login_page(QString server_url, QWidget* parent);

    QToolButton* server_settings() const { return server_settings_; }
    void dock_server_settings();
    QString server() const;
    QString username() const;
    QString password() const;
    void set_username(QString const& username);
    void clear_password();
    void set_server_enabled(bool enabled);
    void set_busy(bool busy, bool server_locked);
    void set_status(QString const& text);
    void show_error(QString message);
    void remember(QString const& username, QString const& server);
    void apply_input_font();
    void focus_input();
    void refresh_theme();

   signals:
    void login_requested();
    void registration_requested();

   private:
    static QStringList recent_accounts();
    void update_identity();
    void choose_recent_account();

    QLabel* avatar_ = nullptr;
    QLineEdit* server_edit_ = nullptr;
    QLineEdit* username_edit_ = nullptr;
    QLineEdit* password_edit_ = nullptr;
    QAction* recent_accounts_action_ = nullptr;
    QToolButton* server_settings_ = nullptr;
    QVBoxLayout* card_layout_ = nullptr;
    QPushButton* login_button_ = nullptr;
    QPushButton* register_button_ = nullptr;
    feedback_label* status_ = nullptr;
};

#endif
