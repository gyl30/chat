#include "outgoing_queue.hpp"

#include <algorithm>
#include <iterator>

#include <QDateTime>
#include <QFileInfo>
#include <QImageReader>
#include <QSet>

namespace
{
QPixmap upload_thumbnail(QString const& path)
{
    QImageReader reader(path);
    reader.setAutoTransform(true);
    auto const size = reader.size();
    if (!size.isValid() || qint64(size.width()) * size.height() > 16 * 1024 * 1024)
    {
        return {};
    }
    auto const thumbnail = QSize(320, 240);
    if (size.width() > thumbnail.width() || size.height() > thumbnail.height())
    {
        reader.setScaledSize(size.scaled(thumbnail, Qt::KeepAspectRatio));
    }
    return QPixmap::fromImage(reader.read());
}
}

file_transfer outgoing_item::upload_transfer() const
{
    auto const progress = confirmed >= 0 && size > 0 ? double(confirmed) / size : -1;
    auto const amount = confirmed < 0 ? file_size(size) : QStringLiteral("%1 / %2").arg(file_size(confirmed), file_size(size));
    if (failed)
    {
        return {unavailable ? file_action::kNone : file_action::kResume, QStringLiteral("已暂停 · ") + amount, progress};
    }
    if (confirmed < 0)
    {
        return {file_action::kCancel, error + QStringLiteral(" · ") + amount};
    }
    return {file_action::kPause, amount, progress};
}

outgoing_queue::outgoing_queue(QObject* parent) : QObject(parent) {}

outgoing_item const* outgoing_queue::find(qint64 client_id) const
{
    auto const found = std::ranges::find(items_, client_id, &outgoing_item::client_id);
    return found != items_.end() ? &*found : nullptr;
}

outgoing_item* outgoing_queue::find_mutable(qint64 client_id)
{
    auto const found = std::ranges::find(items_, client_id, &outgoing_item::client_id);
    return found != items_.end() ? &*found : nullptr;
}

bool outgoing_queue::sending() const
{
    return std::ranges::any_of(items_, [](outgoing_item const& item) { return !item.failed; });
}

outgoing_item& outgoing_queue::add(outgoing_item item)
{
    item.created = QDateTime::currentMSecsSinceEpoch();
    item.thumbnail = upload_thumbnail(item.path);
    items_.push_back(std::move(item));
    return items_.back();
}

void outgoing_queue::set_text(qint64 conversation,
                              qint64 client_id,
                              QString text,
                              quoted_message_data quote,
                              qint64 reply,
                              qint64 created,
                              bool sending,
                              QString rejection,
                              bool unavailable,
                              chat::text_options options)
{
    auto* item = find_mutable(client_id);
    if (!item)
    {
        outgoing_item entry;
        entry.client_id = client_id;
        entry.conversation = conversation;
        entry.text = std::move(text);
        entry.options = options;
        entry.created = created;
        entry.reply = std::move(quote);
        entry.reply.id = reply;
        items_.push_back(std::move(entry));
        item = &items_.back();
    }
    if (!reply)
    {
        item->reply = {};
    }
    item->failed = !rejection.isEmpty();
    item->unavailable = unavailable;
    item->waiting = !sending && !item->failed;
    item->error = std::move(rejection);
    emit changed(conversation);
}

void outgoing_queue::discard_text(qint64 client_id)
{
    if (items_.removeIf([client_id](outgoing_item const& item) { return item.path.isEmpty() && item.client_id == client_id; }) > 0)
    {
        emit changed(0);
    }
}

void outgoing_queue::keep_texts(QList<qint64> const& client_ids)
{
    QSet<qint64> const restored(client_ids.begin(), client_ids.end());
    if (items_.removeIf([&restored](outgoing_item const& item) { return item.path.isEmpty() && !restored.contains(item.client_id); }) > 0)
    {
        emit changed(0);
    }
}

void outgoing_queue::restore_attachment(
    qint64 conversation, qint64 id, QString path, QString caption, qint64 size, qint64 reply, qint64 confirmed, std::optional<voice_data> voice)
{
    if (find(id))
    {
        return;
    }
    outgoing_item item;
    item.client_id = id;
    item.conversation = conversation;
    item.filename = QFileInfo(path).fileName();
    item.path = std::move(path);
    item.caption = std::move(caption);
    item.voice = std::move(voice);
    item.size = size;
    item.reply.id = reply;
    item.failed = true;
    item.confirmed = confirmed;
    item.error = QStringLiteral("已暂停");
    item.thumbnail = upload_thumbnail(item.path);
    items_.push_back(std::move(item));
    emit changed(conversation);
}

void outgoing_queue::progress(qint64 id, qint64 bytes)
{
    auto* item = find_mutable(id);
    if (!item || item->failed || item->confirmed == bytes)
    {
        return;
    }
    item->confirmed = bytes;
    item->error.clear();
    emit changed(item->conversation);
}

void outgoing_queue::cancel(qint64 id)
{
    if (items_.removeIf([&](outgoing_item const& item) { return item.client_id == id; }))
    {
        emit changed(0);
    }
}

void outgoing_queue::fail(qint64 conversation, qint64 client_id, QString const& error)
{
    auto* item = find_mutable(client_id);
    if (!item)
    {
        return;
    }
    item->failed = true;
    if (!item->unavailable)
    {
        item->error = error;
    }
    emit changed(conversation);
}

void outgoing_queue::settle(message_data const& message, qint64 self_user)
{
    if (message.from != self_user || message.client_id <= 0)
    {
        return;
    }
    if (items_.removeIf([&](outgoing_item const& item) { return item.client_id == message.client_id; }) > 0)
    {
        emit changed(message.conversation);
    }
}

bool outgoing_queue::resume(qint64 id)
{
    auto* item = find_mutable(id);
    if (!item || !item->failed)
    {
        return false;
    }
    item->failed = false;
    item->confirmed = -1;
    item->error = QStringLiteral("正在校验文件…");
    return true;
}

void outgoing_queue::interrupt_conversation(qint64 conversation, bool notify)
{
    for (auto& item : items_)
    {
        if (item.conversation == conversation && !item.path.isEmpty())
        {
            item.failed = true;
            item.unavailable = true;
            item.error = QStringLiteral("会话不可用，上传已暂停");
            if (notify)
            {
                emit interrupt_requested(item.client_id, false, item.path);
            }
        }
    }
}

void outgoing_queue::discard_replies(qint64 conversation, qint64 floor)
{
    for (auto& item : items_)
    {
        if (item.conversation == conversation && item.reply.id > 0 && item.reply.id <= floor)
        {
            item.reply = {};
        }
    }
}

void outgoing_queue::pause()
{
    for (auto& item : items_)
    {
        if (item.path.isEmpty())
        {
            item.waiting = !item.failed;
        }
        else if (!item.failed)
        {
            item.failed = true;
            item.error = QStringLiteral("连接已断开，上传已暂停");
        }
    }
}

bool outgoing_queue::apply_rooms(QList<conversation_data> const& rooms)
{
    bool paused = false;
    for (auto& pending : items_)
    {
        if (pending.path.isEmpty())
        {
            continue;
        }
        auto const target = std::ranges::find(rooms, pending.conversation, &conversation_data::id);
        if (target == rooms.end())
        {
            continue;
        }
        if (pending.unavailable)
        {
            pending.unavailable = false;
            pending.error = QStringLiteral("上传已暂停");
        }
        if (!pending.failed && target->speech_blocked())
        {
            paused = pending.failed = true;
            pending.error = target->speech_block_reason() + QStringLiteral("，上传已暂停");
            emit interrupt_requested(pending.client_id, false, pending.path);
        }
    }
    return paused;
}
