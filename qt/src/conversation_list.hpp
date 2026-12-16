#ifndef CHAT_QT_SRC_CONVERSATION_LIST_HPP
#define CHAT_QT_SRC_CONVERSATION_LIST_HPP

#include <QPoint>
#include <QString>
#include <QWidget>
#include <chat/client.hpp>

#include "conversation_data.hpp"

class conversation_delegate;
class QLabel;
class QListView;
class QMenu;
class QPushButton;
class QModelIndex;
class QTimer;
class conversation_model;
class empty_state;

class conversation_list final : public QWidget
{
    Q_OBJECT

   public:
    conversation_list(conversation_model& model, QWidget* parent);

    void set_connection_available(bool available);
    void set_status(QString text);
    void set_query(QString query);
    void refresh_filter();
    void restore_folders(QString const& settings_key);
    void select(qint64 conversation);
    void clear_selection();
    void choose_adjacent(qint64 conversation, int step);
    void watch_mute_expiry();

   signals:
    void conversation_chosen(conversation_data conversation);
    void avatar_clicked(conversation_data conversation);
    void notice(QString message);
    void menu_created(QMenu& menu);
    void local_content_requested(QMenu& menu);
    void notification_expired();
    void pin_requested(qint64 conversation, bool pinned);
    void notification_level_requested(qint64 conversation, chat::notification_level level, qint64 until);
    void unread_mark_requested(qint64 conversation, bool marked);
    void history_view_requested(qint64 conversation, bool hide);
    void mark_read_scope(qint64 conversation, qint64 folder);
    void create_conversation_folder(QString name);
    void rename_conversation_folder(qint64 folder, QString name);
    void delete_conversation_folder(qint64 folder);
    void reorder_conversation_folder(qint64 folder, bool up);
    void move_conversation_to_folder(qint64 conversation, qint64 folder);
    void add_friend_requested();
    void create_group_requested();

   private:
    void toggle_folder(qint64 folder);
    void edit_folder_name(qint64 folder, QString current = {});
    void show_menu(QPoint point);
    void show_folder_menu(QPoint point, QModelIndex const& index);
    void show_room_menu(QPoint point, conversation_data const& room);
    void add_list_actions(QMenu& menu);
    void choose(QModelIndex const& index);

    conversation_model& model_;
    QListView* view_ = nullptr;
    conversation_delegate* delegate_ = nullptr;
    empty_state* empty_ = nullptr;
    QPushButton* add_friend_ = nullptr;
    QPushButton* create_group_ = nullptr;
    QLabel* status_ = nullptr;
    QTimer* expiry_timer_ = nullptr;
    QString query_;
    QString settings_key_;
    bool connection_available_ = true;
};

#endif
