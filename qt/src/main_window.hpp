#ifndef CHAT_QT_SRC_MAIN_WINDOW_HPP
#define CHAT_QT_SRC_MAIN_WINDOW_HPP

#include <memory>

#include <QHash>
#include <QMainWindow>
#include <QString>
#include <QStringList>
#if defined(CHAT_HAVE_XCB)
#include <QAbstractNativeEventFilter>
#endif
#include "message_data.hpp"
#include "voice_recorder.hpp"

class QAction;
class desktop_notifier;
class message_notifications;
class login_page;
class registration_dialog;
class reconnect_controller;
class QDialog;
class QCloseEvent;
class settings_dialog;
class QLabel;
class feedback_label;
class QLineEdit;
class QPushButton;
class QStackedWidget;
class QTimer;
class QToolButton;
class QWidget;
class QSystemTrayIcon;
class chat_widget;
class conversation_dialogs;
class title_bar;
class window_frame;
class client_bridge;

class main_window final : public QMainWindow
#if defined(CHAT_HAVE_XCB)
    ,
                          private QAbstractNativeEventFilter
#endif
{
    Q_OBJECT
   public:
    main_window(QString server_url, voice_input voice, QWidget* parent = nullptr);
    ~main_window() override;

   protected:
    void changeEvent(QEvent* event) override;
    void closeEvent(QCloseEvent* event) override;
    bool confirm_quit();
#if defined(CHAT_HAVE_XCB)
    bool nativeEventFilter(QByteArray const& event_type, void* message, qintptr* result) override;
#endif

   private:
    void setup_window_frame();
    void setup_login_page(QString server_url);
    void setup_chat_page(voice_input voice);
    void setup_system_tray();
    void connect_conversation_preferences_and_avatar();
    void setup_pages();
    void connect_authentication();
    void connect_conversations_and_contacts();
    void connect_group_actions();
    void connect_messages();
    void finish_window_setup();

    enum class pending_action
    {
        kNone,
        kLogin,
        kRegistration,
        kReconnect,
    };

    void start_login();
    void start_registration(QString const& username, QString const& password);
    void authenticate();
    void register_user();
    void logout();
    void show_settings();
    void show_devices();
    void show_blocked_users();
    void confirm_logout();
    void set_login_busy(bool busy);
    void show_login_error(QString message);
    void show_registration_error(QString message);
    void show_chat_page(qint64 user);
    void load_account();
    void begin_reconnect();
    void finish_reconnect();
    void return_to_login(QString message);
    bool reading_conversation(qint64 conversation) const;
    void restore_window(QString const& activation_token = {});
    void update_window_chrome();

    window_frame* frame_ = nullptr;
    title_bar* title_bar_ = nullptr;
    QStackedWidget* pages_ = nullptr;
    login_page* login_page_ = nullptr;
    chat_widget* chat_page_ = nullptr;
    conversation_dialogs* dialogs_ = nullptr;
    registration_dialog* registration_dialog_ = nullptr;
    QSystemTrayIcon* tray_ = nullptr;
    settings_dialog* settings_ = nullptr;
    bool close_to_tray_ = false;
    bool quit_confirmed_ = false;
    QHash<qint64, qint64> unconfirmed_clears_;
    QSet<qint64> presence_users_;
    desktop_notifier* notifier_ = nullptr;
    std::unique_ptr<message_notifications> notifications_;
    reconnect_controller* reconnect_ = nullptr;

    bool connected_ = false;
    bool logout_pending_ = false;
    pending_action pending_action_ = pending_action::kNone;
    QString pending_username_;
    QString pending_password_;
    QString session_server_;
    QString session_username_;

    std::unique_ptr<client_bridge> client_;
};

#endif
