#ifndef CHAT_QT_SRC_GROUPS_PANEL_HPP
#define CHAT_QT_SRC_GROUPS_PANEL_HPP

#include <optional>

#include <QHash>
#include <QObject>
#include <QString>

#include "conversation_data.hpp"
#include "pending_request.hpp"

class QLineEdit;
class QListWidget;
class QListWidgetItem;
class QMenu;
class QPoint;
class QPushButton;
class QStackedWidget;
class QToolButton;
class QWidget;
class avatar_cache;
class conversation_model;
class empty_state;
class join_requests_view;
class sidebar_page_bar;

class groups_panel final : public QObject
{
    Q_OBJECT

   public:
    groups_panel(QWidget& host, QStackedWidget& sidebar, avatar_cache& avatars, conversation_model const& rooms);

    void show();
    void show_requests();
    void close();
    void set_join_requests(qint64 conversation, QList<pending_request> const& requests, qint64 next, bool older, QString const& error);
    void finish_join_response(qint64 conversation, qint64 user, bool accept, QString const& error);
    void set_connection_available(bool available);
    void refresh_theme();

   signals:
    void conversation_requested(conversation_data conversation);
    void members_requested(qint64 conversation, QString title, bool requests);
    void create_requested();
    void join_requested();
    void join_requests_needed(qint64 conversation, qint64 before);
    void join_response_requested(qint64 conversation, qint64 user, bool accept);
    void user_requested(qint64 user, QString username);
    void failed(QString message);

   private:
    QToolButton* make_action(QString const& text, QString const& name);
    QPushButton* make_entry(QString const& text, QString const& name);
    void refresh();
    void setup_requests_page();
    void sync_request_groups();
    void open(QListWidgetItem* row);
    void row_menu(QPoint point);
    std::optional<conversation_data> find_room(qint64 id) const;

    QStackedWidget& sidebar_;
    avatar_cache& avatars_;
    conversation_model const& rooms_;

    QWidget* page_ = nullptr;
    sidebar_page_bar* bar_ = nullptr;
    QLineEdit* search_ = nullptr;
    QToolButton* create_button_ = nullptr;
    QToolButton* join_button_ = nullptr;
    QPushButton* applications_button_ = nullptr;
    QListWidget* list_ = nullptr;
    empty_state* empty_ = nullptr;
    QWidget* requests_page_ = nullptr;
    sidebar_page_bar* requests_bar_ = nullptr;
    join_requests_view* requests_ = nullptr;
    QHash<qint64, qint64> requested_counts_;
};

#endif
