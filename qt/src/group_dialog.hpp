#ifndef CHAT_QT_SRC_GROUP_DIALOG_HPP
#define CHAT_QT_SRC_GROUP_DIALOG_HPP

#include <QDialog>
#include <QPointer>
#include <optional>
#include "member_data.hpp"
#include "conversation_data.hpp"
#include "pending_request.hpp"
#include "user_data.hpp"

class avatar_cache;
class client_bridge;
class group_governance_view;
class chat_widget;
class QLabel;
class QLineEdit;
class QPlainTextEdit;
class QListWidget;
class QPushButton;
class QCheckBox;
class QStackedWidget;
class QToolButton;
class empty_state;
class join_requests_view;
class toast;
class QTimer;
class QScrollArea;

class QVBoxLayout;

class group_dialog final : public QDialog
{
    Q_OBJECT

   public:
    group_dialog(client_bridge& client,
                 qint64 conversation,
                 qint64 self_user,
                 QString const& title,
                 QString const& announcement,
                 bool join_approval,
                 QWidget* parent,
                 chat_widget& chat);
    void open_requests_on_load(bool requests) { open_requests_ = requests; }
    void set_members(qint64 conversation, QList<member_data> members, QString const& error);
    void finish_action(qint64 conversation, bool left, QString const& error);
    void set_contacts(QList<user_data> contacts, QString const& error);
    void set_conversation(std::optional<conversation_data> const& found);
    void discard_history(qint64 conversation, qint64 through);
    void set_error(QString const& error);
    void set_invite(qint64 conversation, QString const& token, QString const& error);
    void set_requests(qint64 conversation, QList<pending_request> requests, qint64 next, bool older, QString const& error);
    void finish_response(qint64 conversation, qint64 user, bool accept, QString const& error);
    void refresh_requests();
    void refresh_notifications();
    void refresh_member_status();

   signals:
    void history_requested(int category);
    void pinned_requested(qint64 message);
    void user_requested(qint64 user, QString username);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    void setup_overview();
    void setup_management(bool join_approval);
    void setup_members(QVBoxLayout* overview);
    void setup_join_requests();
    void connect_member_actions();
    void connect_approval_actions();
    void connect_group_settings();

    void show_member_menu(QPoint point, QPoint popup, bool right_aligned);
    void filter_members();
    void refresh_speech();
    void begin_action();
    void update_actions();
    void update_announcement_preview();
    void update_title();
    void update_request_count(bool more);
    void show_page(QWidget* page);

    bool open_requests_ = false;
    client_bridge& client_;
    chat_widget& chat_;
    avatar_cache* avatars_;
    qint64 conversation_;
    qint64 self_user_;
    qint64 cleared_through_ = 0;
    qint64 pin_id_ = 0;
    QList<member_data> members_;
    QList<user_data> contacts_;
    QString title_;
    QString announcement_;
    bool contacts_ready_ = false;
    bool pending_ = false;
    bool available_ = false;
    bool group_muted_ = false;
    QTimer* speech_expiry_;
    qint64 server_clock_delta_ = 0;
    QListWidget* list_;
    QPushButton* admin_button_;
    QPushButton* rename_button_;
    QToolButton* invite_button_;
    QWidget* details_;
    QToolButton* leave_button_;
    QPushButton* transfer_button_;
    QPushButton* remove_button_;
    QPushButton* ban_button_;
    QPushButton* member_mute_button_;
    QPushButton* dissolve_button_;
    QCheckBox* all_mute_;
    QLineEdit* title_edit_;
    QPlainTextEdit* announcement_edit_;
    QPushButton* announcement_button_;
    QPushButton* clear_announcement_button_;
    QWidget* invite_controls_;
    QLineEdit* invite_edit_;
    QPushButton* create_invite_button_;
    QPushButton* copy_invite_button_;
    QPushButton* revoke_invite_button_;
    QCheckBox* approval_;
    QStackedWidget* pages_;
    QPointer<QWidget> overview_focus_;
    QScrollArea* overview_scroll_;
    QToolButton* back_;
    QToolButton* notification_;
    QToolButton* management_button_;
    QPushButton* requests_button_;
    join_requests_view* requests_;
    QLabel* description_heading_;
    QLabel* announcement_heading_;
    QScrollArea* management_scroll_;
    group_governance_view* governance_ = nullptr;
    toast* toast_;
    QLabel* overview_title_;
    QLabel* overview_avatar_;
    QLabel* overview_count_;
    QLabel* description_;
    QPushButton* edit_description_;
    QPushButton* change_avatar_;
    QPushButton* clear_avatar_;
    QLineEdit* member_search_;
    QLabel* members_heading_;
    empty_state* members_empty_;
    QLabel* overview_announcement_ = nullptr;
    QPushButton* read_announcement_button_;
    QPushButton* overview_pin_;
    QLabel* overview_invite_;
    QPushButton* overview_copy_invite_ = nullptr;
    bool copy_after_create_ = false;
};

#endif
