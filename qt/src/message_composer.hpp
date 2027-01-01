#ifndef CHAT_QT_SRC_MESSAGE_COMPOSER_HPP
#define CHAT_QT_SRC_MESSAGE_COMPOSER_HPP

#include <functional>
#include <optional>
#include <vector>

#include <QElapsedTimer>
#include <QHash>
#include <QList>
#include <QImage>
#include <QString>
#include <QStringList>
#include <QWidget>

#include <chat/client.hpp>

#include "conversation_data.hpp"
#include "message_data.hpp"

class QLabel;
class QMenu;
class QPlainTextEdit;
class QTimer;
class QToolButton;
class bot_commands;
class attachment_menu;
class compose_images;
class contacts_panel;
class conversation_model;
class message_model;
class voice_record_bar;
class voice_recorder;

class message_composer final : public QWidget
{
    Q_OBJECT

   public:
    message_composer(QWidget* parent,
                     conversation_model const& rooms,
                     message_model const& messages,
                     contacts_panel const& contacts,
                     voice_recorder& recorder,
                     std::function<qint64(qint64)> history_floor);

    void reset(qint64 self_user);
    void open(qint64 conversation, bool group);
    void leave();
    void set_connection_available(bool available);
    void set_scroll_target(QWidget& target) { scroll_target_ = &target; }
    void update_state();
    void focus_editor();
    void close_popups();
    void refresh_theme();
    QList<QWidget*> drop_targets() const;
    void set_focus_proxy_for(QWidget& widget) const;

    bool can_send() const;
    void send_preserving_draft(qint64 message, QString command);
    bool recording() const { return recording_.has_value(); }
    bool saving_text() const { return saving_text_.has_value(); }
    bool control_enter_send() const { return control_enter_send_; }
    void set_control_enter_send(bool enabled);
    void stop_typing();

    void flush_draft();
    void restore_drafts(qint64 user, std::vector<chat::compose_draft> const& drafts);
    void apply_synced_draft(chat::compose_draft const& value);
    void load_draft_reply();
    void validate_draft_reply(qint64 conversation, qint64 anchor, qint64 revision, message_data const& message, bool unavailable);
    void discard_draft_reply(qint64 conversation, qint64 through, bool exact = false);
    void finish_text_save(qint64 client_id, QString error);
    void add_unlisted_drafts(QMenu& menu, std::function<bool(qint64)> const& listed);

    void reply_to(qint64 message);
    void clear_reply();
    qint64 reply_target() const { return reply_to_; }
    quoted_message_data quote(qint64 message) const;
    void update_author(qint64 user, QString const& name);
    void update_message(message_data const& message);
    void add_image(QImage image);

   signals:
    void send_message_requested(qint64 conversation, QString text, qint64 reply_to, qint64 client_id, qint64 revision, chat::text_options options);
    void draft_save_requested(qint64 user, qint64 conversation, qint64 revision, qint64 reply, QString text, chat::text_options options);
    void draft_reply_requested(qint64 conversation, qint64 anchor, qint64 revision);
    void typing_requested(qint64 conversation, bool typing);
    void poll_availability_changed(qint64 room, bool allowed);
    void poll_requested(qint64 room);
    void attachment_requested(qint64 conversation);
    void files_pasted(QStringList paths);
    void images_send_requested(qint64 conversation, QList<QImage> images, QString caption);
    void voice_send_requested(qint64 conversation, qint64 client_id, QString path, voice_data voice);
    void screenshot_requested();
    void text_saved(qint64 conversation);
    void notice(QString message);
    void status(QString message);
    void popup_closed();
    void edit_last_requested();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    bool can_queue_text() const;
    struct draft
    {
        QString text;
        qint64 reply = 0;
        qint64 revision = 0;
        chat::text_options options{};
    };
    struct text_save
    {
        qint64 client_id;
        qint64 draft_conversation;
        qint64 revision;
        bool preserve_draft = false;
    };

    QWidget* create_reply_bar();
    QWidget* create_input_bar();
    voice_record_bar* create_record_bar();
    void start_recording();
    void stop_recording(bool send);
    void show_recording(bool visible);
    void setup_attachment_menu();
    void setup_mention_menu();
    void text_changed();
    void show_emoji_picker();
    bool paste_image();
    void show_images();
    bool send_images();
    void send_current_message();
    void draft_edited();
    void save_active_draft();
    void apply_draft();
    void reset_reply(qint64 reply = 0);
    void show_reply(quoted_message_data reply);
    std::optional<conversation_data> room() const;
    struct recording_target
    {
        qint64 conversation;
        qint64 client_id;
    };

    conversation_model const& rooms_;
    message_model const& messages_;
    contacts_panel const& contacts_;
    voice_recorder& recorder_;
    std::optional<recording_target> recording_;
    std::function<qint64(qint64)> history_floor_;
    QWidget* scroll_target_ = nullptr;

    qint64 self_user_ = 0;
    qint64 conversation_ = 0;
    bool group_ = false;
    bool connection_available_ = true;
    bool control_enter_send_ = false;

    QHash<qint64, draft> drafts_;
    QHash<qint64, QList<QImage>> images_;
    std::optional<text_save> saving_text_;
    qint64 reply_to_ = 0;
    quoted_message_data reply_snapshot_;
    qint64 draft_reply_request_ = 0;
    QElapsedTimer last_typing_sent_;

    QTimer* draft_timer_ = nullptr;
    QTimer* typing_idle_timer_ = nullptr;
    QTimer* speech_expiry_ = nullptr;
    QWidget* reply_bar_ = nullptr;
    QLabel* reply_preview_ = nullptr;
    QToolButton* cancel_reply_button_ = nullptr;
    QLabel* speech_notice_ = nullptr;
    compose_images* image_strip_ = nullptr;
    bot_commands* commands_ = nullptr;
    QWidget* input_bar_ = nullptr;
    QPlainTextEdit* editor_ = nullptr;
    QToolButton* attachment_button_ = nullptr;
    attachment_menu* attachment_menu_ = nullptr;
    QToolButton* screenshot_button_ = nullptr;
    QToolButton* mention_button_ = nullptr;
    QToolButton* mention_all_button_ = nullptr;
    QToolButton* markdown_button_ = nullptr;
    QToolButton* emoji_button_ = nullptr;
    QToolButton* send_button_ = nullptr;
    QToolButton* voice_button_ = nullptr;
    voice_record_bar* record_bar_ = nullptr;
};

#endif
