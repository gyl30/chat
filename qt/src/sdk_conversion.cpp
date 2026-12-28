#include "sdk_conversion.hpp"

#include <cstddef>
#include <utility>

#include <QDateTime>

#include <chat/error_text.hpp>
#include <chat/text.hpp>

#include "voice_presentation.hpp"

namespace
{

QString conversation_preview(chat::message const& last)
{
    if (last.deleted)
    {
        return QStringLiteral("消息已撤回");
    }
    if (last.attachment && last.attachment->voice)
    {
        return voice_label(last.attachment->voice->duration_ms);
    }
    if (last.attachment)
    {
        return (last.attachment->media_type.starts_with("image/") ? QStringLiteral("[图片] ") : QStringLiteral("[文件] ")) +
               (last.caption.empty() ? to_attachment_name(last.attachment->filename) : from_utf8(last.caption));
    }
    auto text = from_utf8(last.text);
    return last.content == "poll" ? QStringLiteral("[投票] ") + text : text;
}

QList<mention_data> to_mentions(std::vector<chat::mention> const& values)
{
    QList<mention_data> result;
    for (auto const& value : values)
    {
        result.push_back({value.user, from_utf8(value.username)});
    }
    return result;
}

}

std::string to_utf8(QString const& value)
{
    auto const bytes = value.toUtf8();
    return {bytes.constData(), static_cast<std::size_t>(bytes.size())};
}

QString from_utf8(std::string const& value) { return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size())); }

QString to_attachment_name(std::string const& value) { return from_utf8(chat::without_directional_controls(value)); }

QString display_error(chat::error const& value) { return from_utf8(chat::error_text(value)); }

QList<reaction_data> to_reactions(std::vector<chat::reaction> const& values)
{
    QList<reaction_data> result;
    for (auto const& value : values)
    {
        reaction_data item{from_utf8(value.emoji), {}};
        for (auto user : value.users)
        {
            item.users.push_back(user);
        }
        result.push_back(std::move(item));
    }
    return result;
}

read_positions to_read_positions(std::vector<chat::read_position> const& values)
{
    read_positions positions;
    for (auto const& value : values)
    {
        positions.insert(value.user, value.message);
    }
    return positions;
}

user_data to_user_data(chat::user const& user) { return {user.id, from_utf8(user.username), false, user.avatar, {}, {}, from_utf8(user.nickname)}; }

user_data to_contact_data(chat::contact_entry const& item)
{
    return {item.id,
            from_utf8(item.username),
            false,
            {item.avatar_revision, item.has_avatar},
            from_utf8(item.remark),
            from_utf8(item.group),
            from_utf8(item.nickname)};
}

member_data to_member_data(chat::conversation_member const& user)
{
    return {user.id,
            from_utf8(user.username),
            user.role,
            user.avatar,
            user.speech_until,
            from_utf8(user.nickname),
            from_utf8(user.remark),
            user.joined_message_id};
}

presence_data to_presence_data(chat::presence const& value)
{
    presence_data presence;
    presence.user = value.user;
    presence.online = value.online;
    return presence;
}

quoted_message_data to_reply_data(std::optional<chat::quoted_message> const& reply, remark_lookup const& remarks)
{
    return reply ? quoted_message_data{reply->id,
                                       user_display_name(from_utf8(reply->username), from_utf8(reply->nickname), remarks(reply->from)),
                                       from_utf8(reply->text),
                                       reply->edited_at.value_or(0),
                                       reply->deleted,
                                       reply->from}
                 : quoted_message_data{};
}

message_data to_message_data(chat::message const& value, remark_lookup const& remarks)
{
    message_data message;
    message.forwarded_user = value.forwarded_user;
    message.forwarded_from = user_display_name(from_utf8(value.forwarded_from), {}, remarks(value.forwarded_user));
    message.id = value.id;
    message.acknowledgement_only = value.acknowledgement_only;
    message.conversation = value.conversation;
    message.from = value.from;
    message.username = user_display_name(from_utf8(value.username), from_utf8(value.nickname), remarks(value.from));
    message.avatar = value.avatar;
    message.reaction_revision = value.reaction_revision;
    message.reactions = to_reactions(value.reactions);
    message.mentions = to_mentions(value.mentions);
    message.timestamp = value.timestamp;
    message.text = from_utf8(value.text);
    message.poll = value.poll;
    message.content = QString::fromStdString(value.content);
    message.markdown = value.markdown;
    message.mention_all = value.mention_all;
    message.edited_at = value.edited_at.value_or(0);
    message.deleted = value.deleted;
    message.reply = to_reply_data(value.reply, remarks);
    message.client_id = value.client_id.value_or(0);
    if (value.attachment)
    {
        message.attachment = attachment_data{to_attachment_name(value.attachment->filename),
                                             from_utf8(value.attachment->media_type),
                                             value.attachment->size,
                                             to_voice_data(value.attachment->voice)};
        message.caption = from_utf8(value.caption);
    }
    return message;
}

QList<message_data> to_messages(std::vector<chat::message> const& values, remark_lookup const& remarks)
{
    QList<message_data> messages;
    for (auto const& value : values)
    {
        messages.push_back(to_message_data(value, remarks));
    }
    return messages;
}

conversation_data to_conversation_data(chat::conversation const& item, remark_lookup const& remarks)
{
    conversation_data value;
    value.id = item.id;
    value.folder = item.folder;
    value.nickname = from_utf8(item.nickname);
    value.kind = item.kind;
    value.user = item.user;
    value.username = from_utf8(item.username);
    value.remark = from_utf8(item.remark);
    value.avatar = item.avatar;
    value.member_count = item.member_count;
    value.last_message_id = item.last.id;
    value.last_timestamp = item.last.timestamp;
    value.last_text = conversation_preview(item.last);
    value.unread = item.unread;
    value.hidden = item.hidden;
    value.join_requests = item.join_requests;
    value.notifications = item.notification_level;
    value.mute_until = item.mute_until;
    value.marked_unread = item.marked_unread;
    value.unread_mention = item.unread_mention;
    value.pinned = item.pinned;
    value.pinned_message = to_reply_data(item.pinned_message, remarks);
    value.announcement = from_utf8(item.announcement);
    value.description = from_utf8(item.description);
    value.join_approval = item.join_approval;
    value.speech_role = item.speech_role;
    value.group_muted = item.group_muted;
    value.speech_until = item.speech_until;
    value.server_clock_delta = item.server_time - QDateTime::currentMSecsSinceEpoch();
    return value;
}
