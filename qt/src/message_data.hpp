#ifndef CHAT_QT_SRC_MESSAGE_DATA_HPP
#define CHAT_QT_SRC_MESSAGE_DATA_HPP

#include <QByteArray>
#include <QList>
#include <chat/avatar.hpp>
#include <chat/message.hpp>
#include <QMetaType>
#include <QString>
#include <QtGlobal>
#include <QHash>
#include <optional>

enum class history_page
{
    kUnread,
    kRefresh,
    kAround,
    kLatest,
    kOlder,
    kNewer,
};

enum class send_status
{
    kSent,
    kFailed,
    kUnavailable
};
Q_DECLARE_METATYPE(send_status)

struct voice_data
{
    qint64 duration_ms = 0;
    QByteArray waveform;
};
Q_DECLARE_METATYPE(voice_data)
Q_DECLARE_METATYPE(std::optional<voice_data>)

struct attachment_data
{
    QString filename;
    QString media_type;
    qint64 size = 0;
    std::optional<voice_data> voice{};
};

struct quoted_message_data
{
    qint64 id = 0;
    QString username;
    QString text;
    qint64 edited_at = 0;
    bool deleted = false;
    qint64 from = 0;
};

struct reaction_data
{
    QString emoji;
    QList<qint64> users;
};
Q_DECLARE_METATYPE(QList<reaction_data>)

struct mention_data
{
    qint64 user = 0;
    QString username;
};
Q_DECLARE_METATYPE(QList<mention_data>)

struct message_data
{
    qint64 forwarded_user = 0;
    QString forwarded_from{};
    qint64 id = 0;
    qint64 conversation = 0;
    qint64 from = 0;
    QString username;
    qint64 timestamp = 0;
    QString text;
    qint64 edited_at = 0;
    bool deleted = false;
    quoted_message_data reply;
    std::optional<attachment_data> attachment;
    QString caption;
    chat::avatar_state avatar;
    qint64 reaction_revision = 0;
    QList<reaction_data> reactions;
    QList<mention_data> mentions;
    std::optional<chat::poll_summary> poll;
    QString content = QStringLiteral("message");
    bool markdown = false;
    bool mention_all = false;
    bool acknowledgement_only = false;
    qint64 client_id = 0;
};

Q_DECLARE_METATYPE(message_data)
Q_DECLARE_METATYPE(QList<message_data>)

using read_positions = QHash<qint64, qint64>;
Q_DECLARE_METATYPE(read_positions)

#endif
