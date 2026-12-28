#include "message_notifications.hpp"

#include <algorithm>
#include <utility>

#include "chat_widget.hpp"
#include "desktop_notifier.hpp"
#include "emoji_segments.hpp"
#include "voice_presentation.hpp"

message_notifications::message_notifications(chat_widget& chat,
                                             desktop_notifier& notifier,
                                             std::function<bool()> live,
                                             std::function<bool(qint64)> reading)
    : chat_(chat), notifier_(notifier), live_(std::move(live)), reading_(std::move(reading))
{
}

void message_notifications::set_enabled(bool enabled)
{
    enabled_ = enabled;
    if (!enabled)
    {
        clear();
    }
}

void message_notifications::set_preview(bool preview)
{
    preview_ = preview;
    if (!preview)
    {
        notifier_.clear();
    }
}

void message_notifications::notify(message_data const& message)
{
    if (!enabled_ || !live_() || message.id <= chat_.history_floor(message.conversation) || message.deleted || message.from == chat_.self_user() ||
        reading_(message.conversation))
    {
        return;
    }
    auto const conversation = chat_.conversation(message.conversation);
    if (!conversation)
    {
        pending_.push_back(message);
        return;
    }
    if (conversation->muted() || (conversation->group() && conversation->notifications == chat::notification_level::kMentions && !message.mention_all &&
                                  std::ranges::none_of(message.mentions, [this](auto const& m) { return m.user == chat_.self_user(); })))
    {
        return;
    }
    if (!preview_)
    {
        notifier_.show(QStringLiteral("Chat"), QStringLiteral("收到新消息"));
        return;
    }
    auto const title = !conversation->direct()
                           ? QStringLiteral("%1 · %2").arg(grapheme_prefix(conversation->username, 80), grapheme_prefix(message.username, 80))
                           : grapheme_prefix(message.username, 80);
    auto summary = message.text.simplified();
    if (message.attachment && message.attachment->voice)
    {
        summary = voice_label(message.attachment->voice->duration_ms);
    }
    else if (message.attachment)
    {
        summary = (message.attachment->media_type.startsWith(QStringLiteral("image/")) ? QStringLiteral("图片：") : QStringLiteral("文件：")) +
                  (message.caption.isEmpty() ? message.attachment->filename : message.caption.simplified());
    }
    notifier_.show(title, grapheme_prefix(summary, 120));
}

void message_notifications::retry_pending()
{
    auto const pending = std::exchange(pending_, {});
    for (auto const& message : pending)
    {
        if (chat_.conversation(message.conversation))
        {
            notify(message);
        }
    }
}

void message_notifications::update(message_data const& message)
{
    pending_.removeIf([&message](auto const& value) { return message.deleted && value.id == message.id; });
    for (auto& value : pending_)
    {
        if (value.id == message.id)
        {
            value = message;
        }
    }
}

void message_notifications::discard_through(qint64 conversation, qint64 through)
{
    pending_.removeIf([conversation, through](auto const& message) { return message.conversation == conversation && message.id <= through; });
}

void message_notifications::discard_conversation(qint64 conversation)
{
    pending_.removeIf([conversation](auto const& message) { return message.conversation == conversation; });
}

void message_notifications::clear_pending() { pending_.clear(); }

void message_notifications::clear()
{
    pending_.clear();
    notifier_.clear();
}
