#ifndef CHAT_QT_SRC_CONTACTS_PANEL_HPP
#define CHAT_QT_SRC_CONTACTS_PANEL_HPP

#include <utility>

#include <QHash>
#include <QList>
#include <QModelIndex>
#include <QObject>
#include <QPoint>
#include <QString>
#include <QStringList>

#include <chat/friendship.hpp>

#include "friend_action.hpp"
#include "pending_request.hpp"
#include "user_data.hpp"

class QDialog;
class QLabel;
class QLineEdit;
class QListView;
class QPushButton;
class QStackedWidget;
class QToolButton;
class QWidget;
class add_contact_dialog;
class avatar_cache;
class empty_state;
class friend_list_model;
class sidebar_page_bar;
class user_model;

class contacts_panel final : public QObject
{
    Q_OBJECT

   public:
    contacts_panel(QWidget& host, QStackedWidget& sidebar, avatar_cache& avatars);

    user_model const& model() const { return *model_; }
    bool is_contact(qint64 user) const;
    chat::friendship_state state(qint64 user) const;
    QString remark(qint64 user) const;
    qsizetype incoming_count() const { return incoming_.size(); }
    QList<pending_request> const& incoming_requests() const { return incoming_; }
    bool action_pending(qint64 user) const { return pending_.contains(user); }
    QWidget* dialog_parent() const;

    void reset(QString const& account, qint64 self_user);
    void set_loading();
    void set_connection_available(bool available);
    void refresh_theme();
    void show();
    void show_add_dialog();
    void close();
    void request_action(qint64 user, QString const& username, friend_action action);

    void set_contacts(QList<user_data> contacts);
    void set_presence(qint64 user, bool online, qint64 last_seen);
    void set_groups(QStringList const& groups);
    void show_status(QString message);
    void set_requests(QList<pending_request> incoming, QList<pending_request> outgoing, QString error);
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

    void changed();
    void contacts_updated();
    void contact_renamed(qint64 user, QString name);
    void contact_removed(qint64 user);
    void action_finished(qint64 user, QString error);
    void failed(QString message);
    void informed(QString message);

    void chat_requested(qint64 user, QString username);
    void user_details_requested(qint64 user, QString username);

   private:
    void setup_home();
    void setup_add_dialog();
    void group_menu(QPoint point, QString const& group);
    void friend_menu(QPoint point);
    void filter(QString const& query);
    void update_status();
    void update_actions();
    void select_friend(QModelIndex const& index);
    QString relation_note(qint64 user) const;

    QWidget& host_;
    QStackedWidget& sidebar_;
    avatar_cache& avatars_;
    qint64 self_user_ = 0;
    bool connection_available_ = true;

    user_model* model_ = nullptr;
    friend_list_model* friends_ = nullptr;
    QList<pending_request> incoming_;
    QList<pending_request> outgoing_;
    QHash<qint64, std::pair<friend_action, QString>> pending_;

    QWidget* page_ = nullptr;
    sidebar_page_bar* bar_ = nullptr;
    QLineEdit* search_ = nullptr;
    QToolButton* add_button_ = nullptr;
    QListView* view_ = nullptr;
    empty_state* empty_ = nullptr;
    QLabel* status_ = nullptr;

    add_contact_dialog* add_dialog_ = nullptr;
};

#endif
