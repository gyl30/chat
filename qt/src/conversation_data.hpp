#ifndef CHAT_QT_SRC_CONVERSATION_DATA_HPP
#define CHAT_QT_SRC_CONVERSATION_DATA_HPP

#include <optional>

#include <QList>
#include <chat/conversation.hpp>
#include <QDateTime>
#include <QMetaType>
#include <QString>
#include <QtGlobal>
#include "message_data.hpp"
#include "user_data.hpp"

using conversation_folder_list = QList<QPair<qint64, QString>>;

struct conversation_data
{
    qint64 id = 0;
    chat::conversation_kind kind = chat::conversation_kind::kDirect;
    bool direct() const { return kind == chat::conversation_kind::kDirect; }
    bool group() const { return kind == chat::conversation_kind::kGroup; }
    bool channel() const { return kind == chat::conversation_kind::kChannel; }
    bool subscriber() const { return channel() && speech_role != chat::member_role::kOwner; }
    qint64 folder = 0;
    qint64 user = 0;
    QString username;
    QString remark{};
    QString nickname{};
    QString display_name() const { return user_display_name(username, nickname, remark); }
    qint64 last_message_id = 0;
    qint64 last_timestamp = 0;
    qint64 activity = 0;
    QString last_text;
    quint64 unread = 0;
    bool online = false;
    quint64 member_count = 0;
    chat::avatar_state avatar;
    chat::notification_level notifications = chat::notification_level::kAll;
    qint64 mute_until = 0;
    bool hidden = false;
    std::int64_t join_requests = 0;
    bool marked_unread = false;
    bool unread_mention = false;
    bool muted() const
    {
        return notifications == chat::notification_level::kMuted && (!mute_until || mute_until > QDateTime::currentMSecsSinceEpoch());
    }
    bool pinned = false;
    quoted_message_data pinned_message;
    QString announcement;
    QString description;
    qint64 avatar_key() const { return direct() ? user : -id; }
    bool join_approval = false;
    chat::member_role speech_role = chat::member_role::kMember;
    bool group_muted = false;
    qint64 speech_until = 0;
    qint64 server_clock_delta = 0;
    qint64 server_now() const { return QDateTime::currentMSecsSinceEpoch() + server_clock_delta; }
    bool peer_blocked = false;
    bool speech_blocked() const
    {
        if (channel())
        {
            return subscriber();
        }
        return group() ? speech_role == chat::member_role::kMember && (group_muted || speech_until == -1 || speech_until > server_now()) : peer_blocked;
    }
    QString speech_block_reason() const
    {
        if (subscriber())
        {
            return QStringLiteral("仅频道所有者可发布消息");
        }
        return group() ? QStringLiteral("群聊禁言") : QStringLiteral("已拉黑对方");
    }
};

struct conversation_changes
{
    qint64 user = 0;
    bool complete = false;
    bool replaced = false;
    std::optional<conversation_folder_list> folders;
    QList<conversation_data> conversations;
    QList<qint64> removed;
    QList<user_data> people;
    QString error;
};

Q_DECLARE_METATYPE(conversation_data)
Q_DECLARE_METATYPE(conversation_changes)

#endif
