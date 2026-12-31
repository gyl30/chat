#ifndef CHAT_QT_SRC_MESSAGE_MODEL_HPP
#define CHAT_QT_SRC_MESSAGE_MODEL_HPP

#include <limits>
#include <chat/conversation.hpp>

#include <QAbstractListModel>
#include <QPixmap>
#include "file_presentation.hpp"
#include <QList>
#include <QSet>
#include <QString>

#include "message_data.hpp"
#include "member_data.hpp"

class download_tasks;
class avatar_cache;
class message_images;
class voice_player;

class message_model final : public QAbstractListModel
{
    Q_OBJECT

   public:
    enum role
    {
        kIdRole = Qt::UserRole + 1,
        kUnreadBoundaryRole,
        kChannelRole,
        kFromRole,
        kTimestampRole,
        kTextRole,
        kMarkdownRole,
        kContentRole,
        kPollRole,
        kPollPendingRole,
        kPollDraftRole,
        kOutgoingRole,
        kSenderNameRole,
        kShowSenderRole,
        kForwardedFromRole,
        kReadRole,
        kReadMembersRole,
        kReplyTextRole,
        kReplyTargetRole,
        kEditedAtRole,
        kDeletedRole,
        kAttachmentNameRole,
        kAttachmentSizeRole,
        kTransferRole,
        kDownloadStatusRole,
        kAttachmentTypeRole,
        kCaptionRole,
        kReactionsRole,
        kOwnReactionRole,
        kReactionNamesRole,
        kMentionsRole,
        kMentionedRole,
        kMentionAllRole,
        kImageRole,
        kImageStatusRole,
        kClientIdRole,
        kSendStateRole,
        kSendErrorRole,
        kVoiceRole,
        kVoicePlaybackRole,
    };
    enum send_state
    {
        kSent,
        kSending,
        kWaiting,
        kFailed,
    };
    struct pending_message
    {
        message_data message;
        bool failed = false;
        QString error;
        bool waiting = false;
        file_transfer transfer;
        QPixmap thumbnail;
    };

    explicit message_model(QObject* parent = nullptr, avatar_cache* avatars = nullptr, message_images* images = nullptr);

    int rowCount(QModelIndex const& parent = {}) const override;
    QVariant data(QModelIndex const& index, int role) const override;
    Qt::ItemFlags flags(QModelIndex const& index) const override;

    void set_downloads(download_tasks& downloads);
    void set_voice_player(voice_player const& player);
    void set_self_user(qint64 user);
    void reset(qint64 conversation, chat::conversation_kind kind = chat::conversation_kind::kDirect);
    void set_pending(QList<pending_message> pending);
    void discard_through(qint64 floor);
    void begin_page() { page_changes_.emplace(); }
    void end_page() { page_changes_.reset(); }
    void discard_stored_rows();
    void merge_messages(QList<message_data> messages);
    bool add_message(message_data message);
    void update_message(message_data const& message);
    void set_poll_draft(qint64 message, qint64 choices);
    void set_poll_pending(qint64 message, bool pending);
    void clear_poll_requests();
    void set_poll(qint64 message, chat::poll_summary const& summary);
    bool set_reactions(qint64 message, qint64 revision, QList<reaction_data> reactions);
    void set_read_message(qint64 user, qint64 message);
    qint64 read_position(qint64 user) const { return read_positions_.value(user); }
    void set_read_positions(read_positions positions);
    void update_author(qint64 user, QString const& name);
    void update_member_nickname(qint64 user, QString const& nickname);
    QList<member_data> const& members() const { return members_; }
    void set_members(QList<member_data> members);
    QList<member_data> read_members(qint64 message) const;
    bool can_manage_group() const;
    qint64 unread_boundary() const { return unread_boundary_; }
    void set_unread_boundary(qint64 id);
    QModelIndex message_index(qint64 id) const;
    QModelIndex outgoing_index(qint64 client_id) const;
    QModelIndex next_incoming(qint64 after) const;
    qint64 first_message_id() const;
    qint64 last_message_id() const;

   signals:
    void readers_changed();

   private:
    void notify_read_changes(read_positions const& previous,
                             QList<member_data> const& previous_members,
                             qint64 after = 0,
                             qint64 through = std::numeric_limits<qint64>::max());
    QString quoted_text(quoted_message_data const& reply) const;
    download_tasks* downloads_ = nullptr;
    voice_player const* voices_ = nullptr;
    std::optional<QHash<qint64, message_data>> page_changes_;
    QString participant_name(qint64 id) const;
    void reconcile_page_row(message_data& message) const;
    void observe_avatars(message_data const& message);
    bool apply_update(message_data& current, message_data const& update);
    avatar_cache* avatars_;
    message_images* images_;
    QList<message_data> messages_;
    QList<pending_message> pending_;
    qint64 unread_boundary_ = 0;
    qint64 self_user_ = 0;
    qint64 conversation_ = 0;
    chat::conversation_kind kind_ = chat::conversation_kind::kDirect;
    bool group() const { return kind_ == chat::conversation_kind::kGroup; }
    bool channel() const { return kind_ == chat::conversation_kind::kChannel; }
    QSet<qint64> pending_polls_;
    QHash<qint64, qint64> poll_drafts_;
    read_positions read_positions_;
    QList<member_data> members_;
};

#endif
