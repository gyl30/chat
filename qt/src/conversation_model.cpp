#include "conversation_model.hpp"
#include <chat/text.hpp>
#include "avatar.hpp"

#include <algorithm>
#include <tuple>
#include <utility>

namespace
{
bool listed_before(conversation_data const& a, conversation_data const& b)
{
    return std::tie(a.pinned, a.activity, a.id) > std::tie(b.pinned, b.activity, b.id);
}
}

conversation_model::conversation_model(QObject* parent, avatar_cache* avatars) : QAbstractListModel(parent), avatars_(avatars)
{
    if (avatars_)
    {
        connect(avatars_,
                &avatar_cache::changed,
                this,
                [this](qint64 user)
                {
                    for (int row = 0; row < conversations_.size(); ++row)
                    {
                        auto const& item = conversations_[row];
                        if (item.avatar_key() == user)
                        {
                            auto ix = index_for_conversation(item.id);
                            emit dataChanged(ix, ix, {Qt::DecorationRole});
                        }
                    }
                });
    }
}

Qt::ItemFlags conversation_model::flags(QModelIndex const& index) const
{
    auto result = QAbstractListModel::flags(index);
    if (index.isValid() && !folders_.isEmpty())
    {
        result |= Qt::ItemIsDropEnabled;
        if (conversation_at(index))
        {
            result |= Qt::ItemIsDragEnabled;
        }
    }
    return result;
}

int conversation_model::rowCount(QModelIndex const& parent) const { return parent.isValid() ? 0 : rows_.size(); }

QVariant conversation_model::data(QModelIndex const& index, int role) const
{
    if (!index.isValid())
    {
        return {};
    }
    int const entry = rows_[index.row()];
    if (entry < 0)
    {
        auto const folder = -entry - 1;
        if (role == kFolderHeaderRole)
        {
            return true;
        }
        auto const id = folders_[folder].first;
        if (role == kUnreadRole)
        {
            quint64 count = 0;
            for (auto const& room : conversations_)
            {
                if (room.folder == id && !room.hidden && !room.muted())
                {
                    count += room.unread;
                }
            }
            return count;
        }
        if (role == kCollapsedRole)
        {
            return collapsed_.contains(id);
        }
        if (role == kFolderRole)
        {
            return id;
        }
        if (role == Qt::DisplayRole)
        {
            return folders_[folder].second;
        }
        return {};
    }
    auto const* item = conversation_at(index);
    if (!item)
    {
        return {};
    }

    switch (role)
    {
        case Qt::DisplayRole:
            return item->channel() ? QStringLiteral("频道 #%1 · %2").arg(QString::number(item->id), item->display_name()) : item->display_name();
        case Qt::AccessibleTextRole:
        {
            QStringList labels{data(index, Qt::DisplayRole).toString()};
            if (item->pinned)
            {
                labels << QStringLiteral("已置顶");
            }
            if (item->muted())
            {
                labels << QStringLiteral("免打扰");
            }
            if (item->unread_mention)
            {
                labels << QStringLiteral("有人提及你");
            }
            if (item->unread)
            {
                labels << QStringLiteral("%1 条未读消息").arg(item->unread);
            }
            if (item->marked_unread)
            {
                labels << QStringLiteral("已标记未读");
            }
            return labels.join(QStringLiteral(" · "));
        }
        case kUsernameRole:
            return item->username;
        case kFolderRole:
            return item->folder;
        case kGroupRole:
            return !item->direct();
        case kLastTextRole:
            return item->last_text;
        case kLastTimestampRole:
            return item->last_timestamp;
        case kUnreadMentionRole:
            return item->unread_mention;
        case kUnreadRole:
            return QVariant::fromValue(item->unread);
        case kOnlineRole:
            return item->online;
        case kMutedRole:
            return item->muted();
        case kMarkedRole:
            return item->marked_unread;
        case kPinnedRole:
            return item->pinned;
        case kAvatarNameRole:
            return item->display_name();
        case kAvatarKeyRole:
            return item->avatar_key();
        case Qt::DecorationRole:
            return avatars_ ? QVariant::fromValue(avatars_->image(item->avatar_key())) : QVariant{};
        default:
            return {};
    }
}

void conversation_model::set_folders(conversation_folder_list folders)
{
    if (folders_ == folders)
    {
        return;
    }
    beginResetModel();
    folders_ = std::move(folders);
    rows_ = rows_for(conversations_);
    endResetModel();
}

QList<int> conversation_model::rows_for(QList<conversation_data> const& conversations) const
{
    QList<int> rows;
    QHash<qint64, QList<int>> groups;
    for (int i = 0; i < conversations.size(); ++i)
    {
        groups[conversations[i].folder].append(i);
    }
    for (int i = 0; i < folders_.size(); ++i)
    {
        rows.append(-i - 1);
        rows.append(groups.take(folders_[i].first));
    }
    for (int i = 0; i < conversations.size(); ++i)
    {
        if (groups.contains(conversations[i].folder))
        {
            rows.append(i);
        }
    }
    return rows;
}

void conversation_model::observe_avatars(QList<conversation_data> const& conversations)
{
    if (avatars_)
    {
        for (auto const& item : conversations)
        {
            avatars_->observe(item.avatar_key(), item.avatar);
        }
    }
}

void conversation_model::set_conversations(QList<conversation_data> conversations)
{
    observe_avatars(conversations);
    std::ranges::sort(conversations, listed_before);
    beginResetModel();
    conversations_ = std::move(conversations);
    apply_blocks();
    rows_ = rows_for(conversations_);
    endResetModel();
}

void conversation_model::merge(QList<conversation_data> changed, QList<qint64> const& removed)
{
    if (changed.isEmpty() && removed.isEmpty())
    {
        return;
    }
    if (changed.size() == 1 && removed.isEmpty() && move_changed(changed.front()))
    {
        return;
    }
    QHash<qint64, conversation_data> updates;
    for (auto& item : changed)
    {
        updates.insert(item.id, std::move(item));
    }
    auto merged = conversations_;
    merged.removeIf([&](auto const& item) { return removed.contains(item.id) || updates.contains(item.id); });
    merged.append(updates.values());
    set_conversations(std::move(merged));
}

bool conversation_model::move_changed(conversation_data& changed)
{
    auto const old = index_for_conversation(changed.id);
    if (!old.isValid())
    {
        return false;
    }
    auto const& shown = conversations_[rows_[old.row()]];
    if (shown.folder != changed.folder || shown.hidden != changed.hidden || shown.display_name() != changed.display_name())
    {
        return false;
    }
    observe_avatars({changed});
    changed.peer_blocked = changed.direct() && blocked_.contains(changed.user);
    auto const folder = changed.folder;
    auto conversations = conversations_;
    conversations.removeAt(rows_[old.row()]);
    auto const position = std::ranges::lower_bound(conversations, changed, listed_before) - conversations.begin();
    conversations.insert(position, std::move(changed));
    auto rows = rows_for(conversations);
    auto const row = static_cast<int>(rows.indexOf(static_cast<int>(position)));
    auto const moved = row != old.row();
    if (moved)
    {
        beginMoveRows({}, old.row(), old.row(), {}, row > old.row() ? row + 1 : row);
    }
    conversations_ = std::move(conversations);
    rows_ = std::move(rows);
    if (moved)
    {
        endMoveRows();
    }
    emit dataChanged(index(row), index(row));
    for (int i = 0; i < folders_.size(); ++i)
    {
        if (folders_[i].first == folder)
        {
            auto const header = index(static_cast<int>(rows_.indexOf(-i - 1)));
            emit dataChanged(header, header, {kUnreadRole});
        }
    }
    return true;
}

void conversation_model::set_blocked_users(QSet<qint64> users)
{
    if (users == blocked_)
    {
        return;
    }
    blocked_ = std::move(users);
    apply_blocks();
    if (!rows_.isEmpty())
    {
        emit dataChanged(index(0), index(static_cast<int>(rows_.size()) - 1));
    }
}

void conversation_model::apply_blocks()
{
    for (auto& item : conversations_)
    {
        item.peer_blocked = item.direct() && blocked_.contains(item.user);
    }
}

void conversation_model::discard_through(qint64 conversation, qint64 floor)
{
    auto ix = index_for_conversation(conversation);
    if (!ix.isValid())
    {
        return;
    }
    auto& item = conversations_[rows_[ix.row()]];
    if (item.pinned_message.id <= floor)
    {
        item.pinned_message = {};
    }
    if (item.last_message_id > 0 && item.last_message_id <= floor)
    {
        item.last_message_id = 0;
        item.last_timestamp = 0;
        item.last_text.clear();
        item.unread = 0;
        item.unread_mention = false;
        emit dataChanged(ix, ix, {kLastTextRole, kLastTimestampRole, kUnreadRole, kUnreadMentionRole});
    }
}
void conversation_model::remove_conversation(qint64 conversation)
{
    auto const item = index_for_conversation(conversation);
    if (!item.isValid())
    {
        return;
    }
    beginResetModel();
    conversations_.removeAt(rows_[item.row()]);
    rows_ = rows_for(conversations_);
    endResetModel();
}

void conversation_model::set_online(qint64 user, bool online)
{
    for (int row = 0; row < conversations_.size(); ++row)
    {
        auto& item = conversations_[row];
        if (!item.direct() || item.user != user)
        {
            continue;
        }

        if (item.online == online)
        {
            return;
        }

        item.online = online;
        auto const item_index = index_for_conversation(item.id);
        emit dataChanged(item_index, item_index, {kOnlineRole});
        return;
    }
}

void conversation_model::set_notifications(qint64 conversation, chat::notification_level level, qint64 until)
{
    auto ix = index_for_conversation(conversation);
    if (ix.isValid())
    {
        auto& item = conversations_[rows_[ix.row()]];
        item.notifications = level;
        item.mute_until = until;
        emit dataChanged(ix, ix, {kMutedRole});
    }
}
void conversation_model::set_pinned(qint64 conversation, bool pinned)
{
    auto const item_index = index_for_conversation(conversation);
    if (!item_index.isValid() || conversations_[rows_[item_index.row()]].pinned == pinned)
    {
        return;
    }
    auto item = conversations_[rows_[item_index.row()]];
    item.pinned = pinned;
    move_changed(item);
}

conversation_data const* conversation_model::conversation_at(QModelIndex const& index) const
{
    if (!index.isValid() || index.row() < 0 || index.row() >= rows_.size() || rows_[index.row()] < 0)
    {
        return nullptr;
    }
    return &conversations_[rows_[index.row()]];
}

QModelIndex conversation_model::index_for_conversation(qint64 conversation) const
{
    for (int row = 0; row < rows_.size(); ++row)
    {
        if (rows_[row] >= 0 && conversations_[rows_[row]].id == conversation)
        {
            return index(row, 0);
        }
    }
    return {};
}
