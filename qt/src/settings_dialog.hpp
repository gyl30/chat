#ifndef CHAT_QT_SRC_SETTINGS_DIALOG_HPP
#define CHAT_QT_SRC_SETTINGS_DIALOG_HPP

#include <QDialog>
#include <QIcon>

class QCheckBox;
class QComboBox;
class QHBoxLayout;
class QKeyEvent;
class QLabel;
class QPushButton;
class QStackedWidget;
class QToolButton;
class QVBoxLayout;

class settings_dialog final : public QDialog
{
    Q_OBJECT
   public:
    explicit settings_dialog(QWidget* parent = nullptr);
    void set_account(QString username, QIcon avatar);
    void set_options(bool desktop, bool preview, bool control_enter, bool close_to_tray, bool tray_available);
    void set_online(bool online);

   signals:
    void account_requested();
    void bots_requested();
    void devices_requested();
    void blocked_users_requested();
    void logout_requested();
    void desktop_notifications_changed(bool enabled);
    void message_preview_changed(bool enabled);
    void control_enter_changed(bool enabled);
    void close_to_tray_changed(bool enabled);

   protected:
    void keyPressEvent(QKeyEvent* event) override;

   private:
    void build_header(QVBoxLayout& outer);
    void build_home_page();
    void build_notification_page();
    void build_chat_page();
    void add_scale_choice(QVBoxLayout& chat);
    void add_background_choices(QVBoxLayout& chat);
    void build_desktop_page();
    void connect_navigation();
    void show_page(int page);
    void refresh_header();

    QStackedWidget* pages_ = nullptr;
    QLabel* title_ = nullptr;
    QToolButton* back_ = nullptr;
    QHBoxLayout* header_ = nullptr;
    QToolButton* close_ = nullptr;
    QToolButton* account_ = nullptr;
    QLabel* account_avatar_ = nullptr;
    QLabel* account_name_ = nullptr;
    QPushButton* bots_ = nullptr;
    QPushButton* devices_ = nullptr;
    QCheckBox* desktop_ = nullptr;
    QCheckBox* preview_ = nullptr;
    QCheckBox* control_enter_ = nullptr;
    QCheckBox* close_to_tray_ = nullptr;
    QLabel* tray_unavailable_ = nullptr;
    QComboBox* appearance_ = nullptr;
};

#endif
