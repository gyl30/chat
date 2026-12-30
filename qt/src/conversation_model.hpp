#ifndef CHAT_QT_SRC_CONVERSATION_MODEL_HPP
#define CHAT_QT_SRC_CONVERSATION_MODEL_HPP

#include <QAbstractListModel>
#include <QList>
#include <QSet>

#include "conversation_data.hpp"

class avatar_cache;

class conversation_model final : public QAbstractListModel
{
   public:
    enum role
    {
        kGroupRole = Qt::UserRole + 1,
        kUsernameRole,
        kLastTextRole,
        kLastTimestampRole,
        kUnreadRole,
        kUnreadMentionRole,
        kOnlineRole,
        kMutedRole,
        kMarkedRole,
        kPinnedRole,
        kFolderHeaderRole,
        kCollapsedRole,
        kFolderRole,
        kAvatarKeyRole,
        kAvatarNameRole,
    };

    explicit conversation_model(QObject* parent = nullptr, avatar_cache* avatars = nullptr);

    QSet<qint64> const& collapsed() const { return collapsed_; }
    void set_collapsed(QSet<qint64> folders) { collapsed_ = std::move(folders); }
    Qt::ItemFlags flags(QModelIndex const& index) const override;
    int rowCount(QModelIndex const& parent = {}) const override;
    QVariant data(QModelIndex const& index, int role) const override;

    conversation_folder_list const& folders() const { return folders_; }
    QList<conversation_data> const& items() const { return conversations_; }
    void set_folders(conversation_folder_list folders);
    void set_conversations(QList<conversation_data> conversations);
    void merge(QList<conversation_data> changed, QList<qint64> const& removed);
    void discard_through(qint64 conversation, qint64 floor);
    void remove_conversation(qint64 conversation);
    void set_online(qint64 user, bool online);
    void set_blocked_users(QSet<qint64> users);

    void set_notifications(qint64 conversation, chat::notification_level level, qint64 until);
    void set_pinned(qint64 conversation, bool pinned);
    conversation_data const* conversation_at(QModelIndex const& index) const;
    QModelIndex index_for_conversation(qint64 conversation) const;

   private:
    QList<int> rows_for(QList<conversation_data> const& conversations) const;
    void apply_blocks();
    void observe_avatars(QList<conversation_data> const& conversations);
    bool move_changed(conversation_data& changed);
    conversation_folder_list folders_;
    QSet<qint64> collapsed_;
    QSet<qint64> blocked_;
    QList<int> rows_;
    avatar_cache* avatars_;
    QList<conversation_data> conversations_;
};

#endif
