#ifndef CHAT_QT_SRC_CHAT_WIDGET_HPP
#define CHAT_QT_SRC_CHAT_WIDGET_HPP

#include <QHash>
#include <QPoint>
#include <QPointer>
#include <QDeadlineTimer>
#include <QList>
#include <QModelIndex>
#include <QSet>
#include <QString>
#include <QWidget>
#include <QtGlobal>
#include <QByteArray>
#include <optional>
#include <chat/friendship.hpp>
#include <chat/client.hpp>

#include "conversation_data.hpp"
#include "avatar.hpp"
#include "file_presentation.hpp"
#include "message_data.hpp"
#include "presence_data.hpp"
#include "user_data.hpp"
#include "member_data.hpp"
#include "message_images.hpp"
#include "voice_player.hpp"
#include "voice_recorder.hpp"

class client_bridge;
class join_group_dialog;
class download_tasks;
class QAction;
class QDialog;
class QLabel;
class QLineEdit;
class QListView;
class QPushButton;
class QMenu;
class contacts_panel;
class blocked_users;
class toast;
class request_banner;
class groups_panel;
class conversation_list;
class message_composer;
class chat_header;
class sidebar_header;
class sidebar_search;
class message_selection_bar;
class pinned_message_bar;
class outgoing_queue;
struct outgoing_item;
class reading_navigator;
class QStackedWidget;
class QToolButton;
class QTimer;
class conversation_model;
class empty_state;
class loading_indicator;
class navigation_drawer;
class message_model;
class message_list_view;

class QVBoxLayout;

class chat_widget final : public QWidget
{
    Q_OBJECT

   public:
    explicit chat_widget(voice_input voice, QWidget* parent = nullptr);

    void activate_upload(qint64 id, file_action action);
    void add_upload_actions(QMenu& menu, qint64 id, std::optional<quint64> visit = std::nullopt);
    void set_downloads(download_tasks& downloads);
    void bind_client(client_bridge& client);
    bool connection_available() const { return connection_available_; }
    avatar_cache& avatars() { return avatars_; }
    message_images& images() { return images_; }
    voice_player& voices() { return voices_; }
    contacts_panel& contacts() { return *contacts_; }
    blocked_users& blocks() { return *blocks_; }
    groups_panel& groups() { return *groups_; }
    message_composer& composer() { return *composer_; }
    reading_navigator& reading() { return *reading_; }
    conversation_list& list() { return *conversation_list_; }
    void finish_avatar_update(QString error);
    bool avatar_updating() const { return avatar_updating_; }
    void set_avatar(QByteArray data);
    void clear_avatar();
    conversation_model& rooms() { return *conversations_; }
    void set_user(QString const& username, qint64 user = 0, QString const& server = {});
    void open_conversation(conversation_data conversation);
    void hide_conversation(qint64 conversation);
    qint64 history_floor(qint64 conversation) const { return history_floors_.value(conversation); }
    void discard_history(qint64 conversation, qint64 floor);
    void close_conversation(qint64 conversation);
    void invalidate_draft_replies(QList<qint64> const& conversations);
    void locate_message(qint64 conversation, qint64 message);
    void refresh_theme();
    void set_members(qint64 conversation, QList<member_data> members, QString const& error);
    void set_loading();
    void show_error(QString message);
    void show_info(QString message);
    void finish_group_join(QString error);
    void set_conversations_error(QString message);
    void set_connection_available(bool available);
    void set_connection_status(QString text, bool retry_enabled);
    void apply_conversations(conversation_changes changes);
    void set_presences(QList<presence_data> users);
    void set_presence(presence_data user);
    void set_messages(qint64 conversation,
                      QList<message_data> messages,
                      read_positions positions,
                      history_page page,
                      bool has_more,
                      bool has_newer,
                      std::optional<qint64> first_unread,
                      bool reset,
                      bool local);
    void set_read_message(qint64 conversation, qint64 user, qint64 message);
    void invalidate_members(qint64 conversation);
    void set_typing(qint64 conversation, qint64 user, QString username, bool typing);
    void open_poll_results(client_bridge& client, qint64 room, qint64 message);
    void finish_poll_write(qint64 room, qint64 message, QString error);
    void update_poll(chat::poll_update const& update);
    void add_message(qint64 user, message_data message);
    void update_message(message_data message);
    bool set_reactions(qint64 conversation, qint64 message, qint64 revision, QList<reaction_data> reactions);
    void finish_send(qint64 conversation, qint64 client_id, message_data message, QString error, send_status status);
    void update_pending_text(qint64 conversation,
                             qint64 client_id,
                             QString text,
                             qint64 reply,
                             qint64 created,
                             bool sending,
                             QString rejection,
                             bool unavailable,
                             chat::text_options options);
    void discard_pending_text(qint64 client_id);
    void reconcile_pending_texts(QList<qint64> client_ids);
    void restore_attachment(
        qint64 conversation, qint64 id, QString path, QString caption, qint64 size, qint64 reply, qint64 confirmed, std::optional<voice_data> voice);
    void attachment_progress(qint64 id, qint64 bytes, qint64 total);
    void attachment_cancelled(qint64 id);
    void set_message_error(qint64 user, QString message);
    void set_history_error(qint64 conversation, QString message);

    qint64 active_conversation() const noexcept;
    qint64 latest_message_id() const;
    void read_failed(qint64 conversation);
    qint64 self_user() const { return self_user_; }
    std::optional<conversation_data> conversation(qint64 id) const;
    void set_notifications(qint64 conversation, chat::notification_level level, qint64 until);
    void set_conversation_pinned(qint64 conversation, bool pinned);
    std::optional<presence_data> member_presence(qint64 user) const;
    void show_user_details(qint64 user, QString const& username, QWidget* profile_parent = nullptr);

   signals:
    void avatar_set_requested(QByteArray data);
    void avatar_clear_requested();
    void avatar_update_finished(QString error);
    void conversation_selected(qint64 user, bool group);
    void history_requested(qint64 conversation, history_page page, qint64 cursor = 0);
    void pending_text_action_requested(qint64 client_id, bool discard);
    void delete_message_requested(qint64 conversation, qint64 message);
    void edit_message_requested(qint64 conversation, qint64 message, QString text);
    void reaction_requested(qint64 conversation, qint64 message, QString emoji);

    void profile_access_changed();
    void profile_requested(qint64 user);
    void profile_received(qint64 user, QString username, QString nickname, QString signature);
    void profile_edit_requested(QString nickname, QString signature);
    void connection_availability_changed();
    void contact_remove_requested(qint64 user);
    void settings_requested();
    void reconnect_requested();
    void direct_conversation_requested(qint64 user, QString username);
    void group_create_requested(QString title, QList<qint64> members);
    void group_join_requested(QString token);
    void members_requested(qint64 conversation, qint64 self_user, QString title, bool requests = false);
    void profile_bookmarks_requested(QWidget* parent);
    void bookmark_menu_requested(qint64 message, QAction* action);
    void bookmark_requested(qint64 message, bool bookmarked);
    void chat_history_requested(qint64 conversation, QString title, int category);
    void group_message_pin_requested(qint64 conversation, std::optional<qint64> message);
    void poll_write_requested(qint64 room, qint64 message, qint64 choice);
    void live_poll_added(qint64 room, qint64 message);
    void content_requested(qint64 conversation, qint64 message, QString kind);
    void bundle_requested(qint64 target, QList<qint64> messages);
    void forward_to_contact_requested(qint64 peer, QList<qint64> messages, bool bundle);
    void forward_requested(qint64 target, QList<qint64> messages);
    void attachment_send_requested(
        qint64 conversation, QString path, QString caption, qint64 reply_to, qint64 client_id, std::optional<voice_data> voice);
    void attachment_interrupt_requested(qint64 id, bool cancel, QString path);
    void attachment_open_requested(qint64 conversation, qint64 message, QString filename, bool preview);
    void read_requested(qint64 conversation, qint64 message);
    void history_discarded(qint64 conversation, qint64 through);
    void notification_expired();
    void notification_level_requested(qint64 conversation, chat::notification_level level, qint64 until);
    void unread_mark_requested(qint64 conversation, bool marked);

   protected:
    void resizeEvent(QResizeEvent* event) override;
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    class message_menu;
    QPointer<client_bridge> client_;
    QWidget* create_sidebar();
    void add_local_content(QMenu& menu);
    QWidget* create_chat_panel();
    void close_poll_results();
    void layout_poll_results();
    QWidget* timeline_;
    QWidget* poll_page_ = nullptr;
    QPointer<QWidget> poll_return_focus_;
    QPointer<join_group_dialog> join_dialog_;
    void setup_chat_header(QVBoxLayout* chat_layout);
    void setup_message_list(QVBoxLayout* chat_layout);
    void choose_forward_target(QList<QPersistentModelIndex> const& rows);
    void retract_messages(QList<QPersistentModelIndex> const& rows);
    void show_message_menu(QPoint position);
    void connect_chat_controls();
    void connect_contacts();
    void connect_composer();
    void take_screenshot();

    download_tasks* downloads_ = nullptr;

    void update_author(qint64 user, QString const& name);
    void update_request_banner();
    void open_chat(qint64 user, QString username);
    bool can_send() const;
    void keyPressEvent(QKeyEvent* event) override;
    void create_group();
    void join_group();
    void show_channels(qint64 conversation = 0);
    bool handle_file_drop(QEvent* event);
    void send_images(qint64 conversation, QList<QImage> const& images, QString const& caption);
    void choose_attachment(qint64 target);
    void send_files(qint64 target, QStringList const& paths, qint64 clipboard_id = 0, QString const& caption = {});
    void send_voice(qint64 target, qint64 client_id, QString const& path, voice_data const& voice);
    void queue_outgoing(outgoing_item item);
    void submit(outgoing_item const& item);
    void show_outgoing();
    void settle(message_data const& message);
    void leave_conversation(qint64 conversation);
    void drop_unlisted();
    void edit_message(qint64 conversation, QPersistentModelIndex const& target);
    bool can_edit(QModelIndex const& index) const;
    void edit_last_message();
    void reply_on_double_click(QModelIndex const& index);
    void deactivate_conversation();
    void show_outgoing_menu(QModelIndex const& index, QPoint position);
    void show_read_details(qint64 conversation, qint64 message);
    void update_chat_header(QString const& username);
    void update_empty_hint();
    void update_drawer_account();
    void update_pinned_message();
    void set_message_status(QString message);
    void update_chat_status();
    void load_visible_images();

    avatar_cache avatars_;
    message_images images_;
    voice_player voices_;
    voice_recorder recorder_;
    bool avatar_updating_ = false;
    QAction* message_search_action_ = nullptr;
    QAction* global_search_action_ = nullptr;
    sidebar_search* sidebar_search_ = nullptr;
    sidebar_header* header_bar_ = nullptr;
    navigation_drawer* drawer_ = nullptr;
    QLabel* file_drop_hint_ = nullptr;
    toast* toast_ = nullptr;
    chat_header* header_ = nullptr;
    pinned_message_bar* pinned_bar_ = nullptr;
    struct peer_typing
    {
        QString username;
        QDeadlineTimer expiry;
    };
    QHash<qint64, peer_typing> typing_users_;
    QToolButton* connection_status_ = nullptr;
    QLabel* message_status_ = nullptr;
    loading_indicator* message_loading_ = nullptr;
    QLabel* empty_conversation_hint_ = nullptr;
    QStackedWidget* chat_headers_ = nullptr;
    message_selection_bar* selection_ = nullptr;
    message_list_view* messages_view_ = nullptr;
    QHash<qint64, qint64> history_floors_;
    bool visible_message(message_data& message) const;
    outgoing_queue* outgoing_ = nullptr;
    conversation_model* conversations_ = nullptr;
    contacts_panel* contacts_ = nullptr;
    blocked_users* blocks_ = nullptr;
    groups_panel* groups_ = nullptr;
    request_banner* request_banner_ = nullptr;
    message_composer* composer_ = nullptr;
    reading_navigator* reading_ = nullptr;
    conversation_list* conversation_list_ = nullptr;
    message_model* messages_ = nullptr;
    QHash<qint64, presence_data> presence_;
    qint64 self_user_ = 0;
    QString self_username_;
    QString self_nickname_;
    qint64 active_conversation_ = 0;
    qint64 active_peer_ = 0;
    qint64 unlisted_ = 0;
    chat::conversation_kind active_kind_ = chat::conversation_kind::kDirect;
    bool active_group() const { return active_kind_ == chat::conversation_kind::kGroup; }
    bool active_channel() const { return active_kind_ == chat::conversation_kind::kChannel; }
    QString active_username_;
    quint64 conversation_visit_ = 0;
    bool connection_available_ = true;
};

#endif
