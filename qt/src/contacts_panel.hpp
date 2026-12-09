#ifndef CHAT_QT_SRC_CONTACTS_PANEL_HPP
#define CHAT_QT_SRC_CONTACTS_PANEL_HPP

#include <optional>
#include <utility>

#include <QHash>
#include <QList>
#include <QModelIndex>
#include <QObject>
#include <QPoint>
#include <QString>
#include <QStringList>

#include <chat/friendship.hpp>

#include "conversation_data.hpp"
#include "user_data.hpp"

class QDialog;
class QLabel;
class QLineEdit;
class QListView;
class QListWidget;
class QPushButton;
class QStackedWidget;
class QToolButton;
class QWidget;
class avatar_cache;
class conversation_model;
class empty_state;
class feedback_label;
class friend_list_model;
class user_model;

enum class friend_action
{
    kAdd,
    kAccept,
    kReject,
    kCancel,
};

class contacts_panel final : public QObject
{
    Q_OBJECT

   public:
    contacts_panel(QWidget& host, avatar_cache& avatars, conversation_model const& rooms);

    user_model const& model() const { return *model_; }
    bool is_contact(qint64 user) const;
    chat::friendship_state state(qint64 user) const;
    QString remark(qint64 user) const;
    qsizetype incoming_count() const { return incoming_.size(); }
    bool action_pending(qint64 user) const { return pending_.contains(user); }
    QWidget* dialog_parent() const;

    void reset(QString const& account, qint64 self_user);
    void set_loading();
    void set_connection_available(bool available);
    void refresh_theme();
    void show();
    void show_add_dialog();
    void close();
    void show_feedback(QString const& message);
    void clear_feedback();
    void request_action(qint64 user, QString const& username, friend_action action);

    void set_contacts(QList<user_data> contacts);
    void set_presence(qint64 user, bool online, qint64 last_seen);
    void set_groups(QStringList const& groups);
    void show_status(QString message);
    void set_requests(QList<user_data> incoming, QList<user_data> outgoing, QString error);
    void set_search_results(QList<user_data> users, quint64 request);
    void set_search_error(QString message, quint64 request);
    void finish_action(qint64 user, QString error);

   signals:
    void user_search_requested(QString query, quint64 request);
    void remark_requested(qint64 user, QString remark);
    void friend_move_requested(qint64 user, QString group);
    void friend_group_create_requested(QString name);
    void friend_group_rename_requested(QString group, QString name);
    void friend_group_delete_requested(QString group);
    void add_requested(qint64 user);
    void respond_requested(qint64 user, bool accept);
    void cancel_requested(qint64 user);

    void changed();
    void contacts_updated();
    void contact_renamed(qint64 user, QString name);
    void contact_removed(qint64 user);
    void action_finished(qint64 user, QString error);
    void notice(QString message);

    void chat_requested(qint64 user, QString username);
    void conversation_requested(conversation_data conversation);
    void members_requested(qint64 conversation, QString title, bool requests);
    void group_create_requested();
    void group_join_requested();
    void user_details_requested(qint64 user, QString username);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    void setup_home();
    void setup_add_dialog();
    void setup_requests();
    void group_menu(QPoint point, QString const& group);
    void friend_menu(QPoint point);
    void show_home();
    void show_requests();
    void filter(QString const& query);
    void update_status();
    void update_actions();
    void set_add_status(QString message = {});
    void search_users();
    void select_friend(QModelIndex const& index);
    void select_add_user(QModelIndex const& index);
    std::optional<conversation_data> find_room(qint64 id) const;

    QWidget& host_;
    avatar_cache& avatars_;
    conversation_model const& rooms_;
    qint64 self_user_ = 0;
    bool connection_available_ = true;

    user_model* model_ = nullptr;
    friend_list_model* friends_ = nullptr;
    QList<user_data> incoming_;
    QList<user_data> outgoing_;
    QHash<qint64, std::pair<friend_action, QString>> pending_;

    QDialog* dialog_ = nullptr;
    QStackedWidget* pages_ = nullptr;
    feedback_label* feedback_ = nullptr;
    QLineEdit* search_ = nullptr;
    QToolButton* add_button_ = nullptr;
    QListView* view_ = nullptr;
    empty_state* empty_ = nullptr;
    QLabel* status_ = nullptr;
    QPushButton* requests_button_ = nullptr;
    QLabel* requests_icon_ = nullptr;
    QLabel* requests_arrow_ = nullptr;
    QLabel* requests_summary_ = nullptr;
    QLabel* requests_badge_ = nullptr;

    QLabel* requests_status_ = nullptr;
    QListWidget* incoming_list_ = nullptr;
    QListWidget* outgoing_list_ = nullptr;
    QLabel* incoming_title_ = nullptr;
    QLabel* outgoing_title_ = nullptr;
    QPushButton* accept_button_ = nullptr;
    QPushButton* reject_button_ = nullptr;
    QPushButton* cancel_button_ = nullptr;

    QDialog* add_dialog_ = nullptr;
    QLineEdit* add_search_ = nullptr;
    QPushButton* add_search_button_ = nullptr;
    QLabel* add_status_ = nullptr;
    user_model* add_users_ = nullptr;
    QListView* add_users_view_ = nullptr;
    quint64 add_request_ = 0;
};

#endif
