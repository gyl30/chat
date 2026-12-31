#include "message_model.hpp"
#include "download_tasks.hpp"
#include "avatar.hpp"
#include "emoji_segments.hpp"
#include "message_images.hpp"
#include "voice_player.hpp"

#include <QDateTime>
#include <QStringList>

#include <algorithm>
#include <iterator>
#include <utility>

namespace
{

bool member_read(member_data const& member, qint64 self, qint64 message, read_positions const& positions)
{
    return member.id != self && member.joined_message_id < message && positions.value(member.id) >= message;
}

bool receipt_read(bool group, qint64 self, qint64 message, read_positions const& positions, QList<member_data> const& members)
{
    if (group)
    {
        return std::ranges::any_of(members, [&](auto const& member) { return member_read(member, self, message, positions); });
    }
    for (auto it = positions.cbegin(); it != positions.cend(); ++it)
    {
        if (it.key() != self && it.value() >= message)
        {
            return true;
        }
    }
    return false;
}

bool merge_poll(message_data& message, chat::poll_summary const& summary)
{
    if (message.deleted || (message.poll && message.poll->revision >= summary.revision))
    {
        return false;
    }
    message.poll = summary;
    return true;
}

bool update_quote(quoted_message_data& reply, message_data const& target)
{
    if (reply.id != target.id || !reply.id || reply.deleted || (!target.deleted && target.edited_at <= reply.edited_at))
    {
        return false;
    }
    reply = {target.id, target.username, grapheme_prefix(target.text, 160), target.edited_at, target.deleted, target.from};
    return true;
}

void merge_reply(quoted_message_data& reply, const QList<message_data>& messages)
{
    if (reply.id)
    {
        const auto source = std::ranges::lower_bound(messages, reply.id, {}, &message_data::id);
        if (source != messages.end())
        {
            update_quote(reply, *source);
        }
    }
}

bool merge_update(message_data& current, const message_data& update)
{
    if (current.deleted)
    {
        return false;
    }
    if (update.deleted)
    {
        current = update;
        return true;
    }
    bool changed = false;
    if (update.edited_at > current.edited_at)
    {
        current.text = update.text;
        current.edited_at = update.edited_at;
        current.mentions = update.mentions;
        current.markdown = update.markdown;
        changed = true;
    }
    if (update.reaction_revision > current.reaction_revision)
    {
        current.reaction_revision = update.reaction_revision;
        current.reactions = update.reactions;
        changed = true;
    }
    if (update.reply.id == current.reply.id && !current.reply.deleted && (update.reply.deleted || update.reply.edited_at > current.reply.edited_at))
    {
        current.reply = update.reply;
        changed = true;
    }
    return (update.poll && merge_poll(current, *update.poll)) || changed;
}

}

message_model::message_model(QObject* parent, avatar_cache* avatars, message_images* images)
    : QAbstractListModel(parent), avatars_(avatars), images_(images)
{
    if (images_)
    {
        connect(images_,
                &message_images::changed,
                this,
                [this](qint64 message)
                {
                    for (int row = 0; row < messages_.size(); ++row)
                    {
                        if (messages_[row].id == message)
                        {
                            emit dataChanged(index(row, 0), index(row, 0), {kImageRole, kImageStatusRole});
                        }
                    }
                });
    }
    if (avatars_)
    {
        connect(avatars_,
                &avatar_cache::changed,
                this,
                [this](qint64 user)
                {
                    for (int row = 0; row < messages_.size(); ++row)
                    {
                        auto const& item = messages_[row];
                        if (item.from == user ||
                            (item.poll && std::ranges::find(item.poll->recent, user, &chat::poll_voter::id) != item.poll->recent.end()))
                        {
                            emit dataChanged(index(row, 0), index(row, 0), {Qt::DecorationRole});
                        }
                    }
                });
    }
}

void message_model::set_voice_player(voice_player const& player)
{
    voices_ = &player;
    connect(&player,
            &voice_player::changed,
            this,
            [this](qint64 message)
            {
                if (auto row = message_index(message); row.isValid())
                {
                    emit dataChanged(row, row, {kVoicePlaybackRole});
                }
            });
}

QString message_model::quoted_text(quoted_message_data const& reply) const
{
    if (reply.deleted)
    {
        return QStringLiteral("消息已撤回");
    }
    if (auto row = message_index(reply.id); row.isValid() && row.row() < messages_.size())
    {
        auto const& quoted = messages_[row.row()];
        if (!quoted.deleted && quoted.attachment && quoted.attachment->voice)
        {
            return voice_label(quoted.attachment->voice->duration_ms);
        }
    }
    return reply.text;
}

void message_model::set_downloads(download_tasks& downloads)
{
    downloads_ = &downloads;
    connect(&downloads,
            &download_tasks::changed,
            this,
            [this](QList<download_source> const& sources)
            {
                auto notify_attachment = [this](QModelIndex row)
                {
                    if (row.isValid() && messages_.at(row.row()).attachment && !messages_.at(row.row()).deleted)
                    {
                        emit dataChanged(row, row, {kDownloadStatusRole, kTransferRole});
                    }
                };
                if (sources.isEmpty())
                {
                    for (int row = 0; row < messages_.size(); ++row)
                    {
                        notify_attachment(index(row));
                    }
                    return;
                }
                for (auto const& source : sources)
                {
                    if (source.conversation == conversation_ && source.message && !source.item)
                    {
                        notify_attachment(message_index(source.message));
                    }
                }
            });
}

QString message_model::participant_name(qint64 id) const
{
    if (id == self_user_)
    {
        return QStringLiteral("我");
    }
    const auto member = std::ranges::find(members_, id, &member_data::id);
    if (member != members_.end())
    {
        return member->display_name();
    }
    const auto sender = std::ranges::find(messages_, id, &message_data::from);
    return sender != messages_.end() ? sender->username : QStringLiteral("用户 %1").arg(id);
}

bool message_model::can_manage_group() const
{
    return group() &&
           std::ranges::any_of(members_, [this](auto const& member) { return member.id == self_user_ && member.role != chat::member_role::kMember; });
}

int message_model::rowCount(QModelIndex const& parent) const { return parent.isValid() ? 0 : messages_.size() + pending_.size(); }

Qt::ItemFlags message_model::flags(QModelIndex const& index) const
{
    auto flags = QAbstractListModel::flags(index);
    if (index.isValid() && (index.row() >= messages_.size() || messages_[index.row()].deleted))
    {
        flags &= ~Qt::ItemIsSelectable;
    }
    return flags;
}

QVariant message_model::data(QModelIndex const& index, int role) const
{
    if (!index.isValid() || index.row() < 0 || index.row() >= rowCount())
    {
        return {};
    }

    auto const pending = index.row() >= messages_.size();
    if (pending)
    {
        auto const& item = pending_[index.row() - messages_.size()];
        switch (role)
        {
            case kSendStateRole:
                if (item.failed)
                {
                    return kFailed;
                }
                return item.waiting ? kWaiting : kSending;
            case kSendErrorRole:
                return item.error;
            case kReadRole:
            case kReadMembersRole:
                return {};
            case kImageRole:
                return item.thumbnail.isNull() ? QVariant{} : QVariant::fromValue(item.thumbnail);
            case kImageStatusRole:
                return item.thumbnail.isNull() ? QVariant{} : QVariant(QString{});
            case kTransferRole:
                return QVariant::fromValue(item.transfer);
            default:
                break;
        }
    }
    auto const& message = pending ? pending_[index.row() - messages_.size()].message : messages_[index.row()];
    auto const outgoing = message.from == self_user_;
    switch (role)
    {
        case kChannelRole:
            return channel();
        case kUnreadBoundaryRole:
            return !pending && unread_boundary_ > 0 && unread_boundary_ == message.id;
        case kIdRole:
            return message.id;
        case kClientIdRole:
            return message.client_id;
        case kSendStateRole:
            return kSent;
        case kSendErrorRole:
            return QString{};
        case kFromRole:
            return message.from;
        case kTimestampRole:
            return message.timestamp;
        case Qt::AccessibleTextRole:
        {
            QStringList parts{outgoing ? QStringLiteral("你") : message.username};
            if (message.timestamp > 0)
            {
                parts.push_back(QDateTime::fromMSecsSinceEpoch(message.timestamp).toLocalTime().toString(QStringLiteral("yyyy-MM-dd HH:mm")));
            }
            if (!message.deleted && message.reply.id > 0)
            {
                parts.push_back(QStringLiteral("回复 %1：%2")
                                    .arg(message.reply.username, message.reply.deleted ? QStringLiteral("消息已撤回") : message.reply.text));
            }
            parts.push_back(data(index, kTextRole).toString());
            if (pending)
            {
                auto const& item = pending_[index.row() - messages_.size()];
                parts.push_back(item.failed            ? QStringLiteral("发送失败：%1").arg(item.error)
                                : item.waiting         ? QStringLiteral("等待发送")
                                : item.error.isEmpty() ? QStringLiteral("发送中…")
                                                       : item.error);
            }
            if (!message.deleted)
            {
                if (!channel() && message.edited_at > 0)
                {
                    parts.push_back(QStringLiteral("已编辑"));
                }
                if (data(index, kMentionedRole).toBool())
                {
                    parts.push_back(QStringLiteral("提及你"));
                }
                if (outgoing && data(index, kReadRole).toBool())
                {
                    parts.push_back(QStringLiteral("已读"));
                }
                for (auto const& reaction : message.reactions)
                {
                    parts.push_back(QStringLiteral("表情回应 %1 %2 人").arg(reaction.emoji).arg(reaction.users.size()));
                }
            }
            return parts.join(QStringLiteral("；"));
        }
        case kPollDraftRole:
            return poll_drafts_.value(message.id);
        case kPollPendingRole:
            return pending_polls_.contains(index.data(kIdRole).toLongLong());
        case kPollRole:
        {
            if (!message.poll || message.deleted)
            {
                return {};
            }
            return QVariant::fromValue(*message.poll);
        }
        case kContentRole:
            return message.deleted ? QString{} : message.content;
        case kMarkdownRole:
            return message.markdown && !message.deleted;
        case Qt::DisplayRole:
        case kTextRole:
            if (message.deleted)
            {
                return QStringLiteral("消息已撤回");
            }
            if (message.attachment && message.attachment->voice)
            {
                return voice_label(message.attachment->voice->duration_ms);
            }
            if (message.attachment)
            {
                auto const& file = *message.attachment;
                auto text = QStringLiteral("%1：%2\n%3 KiB")
                                .arg(file.media_type.startsWith(QStringLiteral("image/")) ? QStringLiteral("图片") : QStringLiteral("文件"),
                                     file.filename,
                                     QString::number(file.size / 1024.0, 'f', 1));
                return message.caption.isEmpty() ? text : text + u'\n' + message.caption;
            }
            return message.text;
        case kDownloadStatusRole:
            return downloads_ && message.attachment && !message.deleted ? downloads_->summary({message.conversation, message.id}) : QString{};
        case kTransferRole:
            return QVariant::fromValue(downloads_ && message.attachment && !message.deleted ? downloads_->transfer({message.conversation, message.id})
                                                                                            : file_transfer{});
        case kAttachmentSizeRole:
            return message.attachment ? message.attachment->size : 0;
        case kAttachmentNameRole:
            return !message.deleted && message.attachment ? message.attachment->filename : QString{};
        case kVoiceRole:
            return !message.deleted && message.attachment && message.attachment->voice ? QVariant::fromValue(*message.attachment->voice) : QVariant{};
        case kVoicePlaybackRole:
            return QVariant::fromValue(voices_ && !pending && !message.deleted ? voices_->playback(message.id) : voice_playback{});
        case kAttachmentTypeRole:
            return !message.deleted && message.attachment ? message.attachment->media_type : QString{};
        case kCaptionRole:
            return !message.deleted && message.attachment ? message.caption : QString{};
        case kImageRole:
            return images_ && !message.deleted ? QVariant::fromValue(images_->image(message.id)) : QVariant{};
        case kImageStatusRole:
            return images_ && !message.deleted ? QVariant(images_->status(message.id)) : QVariant{};
        case kReactionsRole:
            return QVariant::fromValue(message.deleted ? QList<reaction_data>{} : message.reactions);
        case kReactionNamesRole:
        {
            QStringList groups;
            if (!message.deleted)
            {
                for (const auto& reaction : message.reactions)
                {
                    QStringList names;
                    for (auto id : reaction.users)
                    {
                        names.append(participant_name(id));
                    }
                    groups.append(names.join(QStringLiteral("、")));
                }
            }
            return groups;
        }
        case kOwnReactionRole:
            if (!message.deleted)
            {
                for (auto const& reaction : message.reactions)
                {
                    if (reaction.users.contains(self_user_))
                    {
                        return reaction.emoji;
                    }
                }
            }
            return QString{};
        case kOutgoingRole:
            return outgoing;
        case kMentionsRole:
            return QVariant::fromValue(message.deleted ? QList<mention_data>{} : message.mentions);
        case kMentionAllRole:
            return !message.deleted && message.mention_all;
        case kMentionedRole:
            return !message.deleted && group() &&
                   (message.mention_all || std::ranges::any_of(message.mentions, [this](auto const& mention) { return mention.user == self_user_; }));
        case kForwardedFromRole:
            return message.deleted ? QString{} : message.forwarded_from;
        case kSenderNameRole:
            return message.username;
        case kShowSenderRole:
            return group() && !outgoing && !message.deleted;
        case kDeletedRole:
            return message.deleted;
        case kEditedAtRole:
            return message.edited_at;
        case kReplyTargetRole:
            return !pending && !message.deleted && !message.reply.deleted ? message.reply.id : 0;
        case kReplyTextRole:
            return !message.deleted && message.reply.id > 0 ? QStringLiteral("↪ %1\n%2").arg(message.reply.username, quoted_text(message.reply))
                                                            : QString{};
        case kReadRole:
            if (channel() || !outgoing || message.deleted)
            {
                return {};
            }
            return receipt_read(group(), self_user_, message.id, read_positions_, members_);
        case kReadMembersRole:
            if (!group() || members_.isEmpty() || message.deleted || message.from != self_user_)
            {
                return {};
            }
            return true;
        case Qt::DecorationRole:
            return avatars_ ? QVariant::fromValue(avatars_->image(message.from)) : QVariant{};
        default:
            return {};
    }
}

void message_model::reset(qint64 conversation, chat::conversation_kind kind)
{
    beginResetModel();
    end_page();
    pending_polls_.clear();
    poll_drafts_.clear();
    unread_boundary_ = 0;
    conversation_ = conversation;
    kind_ = kind;
    read_positions_.clear();
    members_.clear();
    messages_.clear();
    pending_.clear();
    endResetModel();
}

QModelIndex message_model::outgoing_index(qint64 client_id) const
{
    auto matches = [this, client_id](const message_data& message) { return message.from == self_user_ && message.client_id == client_id; };
    auto stored = std::ranges::find_if(messages_, matches);
    if (stored != messages_.end())
    {
        return index(stored - messages_.begin());
    }
    auto pending = std::ranges::find_if(pending_, [&](const pending_message& item) { return matches(item.message); });
    return pending != pending_.end() ? index(messages_.size() + (pending - pending_.begin())) : QModelIndex{};
}

QModelIndex message_model::message_index(qint64 id) const
{
    auto it = std::ranges::lower_bound(messages_, id, {}, &message_data::id);
    return it != messages_.end() && it->id == id ? index(it - messages_.begin(), 0) : QModelIndex{};
}

QModelIndex message_model::next_incoming(qint64 after) const
{
    auto it = std::ranges::upper_bound(messages_, after, {}, &message_data::id);
    while (it != messages_.end() && (it->deleted || it->from == self_user_))
    {
        ++it;
    }
    return it == messages_.end() ? QModelIndex{} : index(it - messages_.begin(), 0);
}

void message_model::set_unread_boundary(qint64 id)
{
    if (id == unread_boundary_)
    {
        return;
    }
    auto old = message_index(unread_boundary_);
    unread_boundary_ = id;
    for (auto row : {old, message_index(id)})
    {
        if (row.isValid())
        {
            emit dataChanged(index(std::max(0, row.row() - 1), 0), row, {kUnreadBoundaryRole, Qt::SizeHintRole});
        }
    }
}

void message_model::set_pending(QList<pending_message> pending)
{
    pending.removeIf(
        [this](pending_message const& item)
        {
            return std::ranges::any_of(messages_,
                                       [&item](message_data const& stored)
                                       { return stored.client_id == item.message.client_id && stored.from == item.message.from; });
        });
    for (int row = pending_.size() - 1; row >= 0; --row)
    {
        auto const client_id = pending_[row].message.client_id;
        if (std::ranges::any_of(pending, [client_id](auto const& item) { return item.message.client_id == client_id; }))
        {
            continue;
        }
        beginRemoveRows({}, messages_.size() + row, messages_.size() + row);
        pending_.removeAt(row);
        endRemoveRows();
    }
    for (int row = 0; row < pending.size(); ++row)
    {
        auto& item = pending[row];
        if (row == pending_.size() || pending_[row].message.client_id != item.message.client_id)
        {
            beginInsertRows({}, messages_.size() + row, messages_.size() + row);
            pending_.insert(row, std::move(item));
            endInsertRows();
        }
        else
        {
            pending_[row] = std::move(item);
            auto const changed = index(messages_.size() + row, 0);
            emit dataChanged(changed,
                             changed,
                             {Qt::DisplayRole, Qt::AccessibleTextRole, kTextRole, kSendStateRole, kSendErrorRole, kTransferRole, kReplyTextRole});
        }
    }
}

void message_model::discard_through(qint64 floor)
{
    if (page_changes_)
    {
        page_changes_->removeIf([floor](auto it) { return it.key() <= floor; });
    }
    poll_drafts_.removeIf([floor](auto it) { return it.key() <= floor; });
    auto end = std::ranges::upper_bound(messages_, floor, {}, &message_data::id);
    if (end != messages_.begin())
    {
        beginRemoveRows({}, 0, static_cast<int>(end - messages_.begin() - 1));
        messages_.erase(messages_.begin(), end);
        endRemoveRows();
    }
    for (int i = 0; i < messages_.size(); ++i)
    {
        auto& reply = messages_[i].reply;
        if (reply.id > 0 && reply.id <= floor)
        {
            reply = {};
            emit dataChanged(index(i), index(i), {kReplyTextRole});
        }
    }
}

void message_model::reconcile_page_row(message_data& message) const
{
    if (!page_changes_)
    {
        return;
    }
    if (auto it = page_changes_->constFind(message.id); it != page_changes_->cend())
    {
        merge_update(message, *it);
    }
    if (auto source = page_changes_->constFind(message.reply.id); source != page_changes_->cend())
    {
        update_quote(message.reply, *source);
    }
}

void message_model::discard_stored_rows()
{
    poll_drafts_.clear();
    if (!messages_.isEmpty())
    {
        beginRemoveRows({}, 0, messages_.size() - 1);
        messages_.clear();
        unread_boundary_ = 0;
        endRemoveRows();
    }
}

void message_model::observe_avatars(message_data const& message)
{
    if (!avatars_)
    {
        return;
    }
    avatars_->observe(message.from, message.avatar);
    if (message.poll)
    {
        for (const auto& voter : message.poll->recent)
        {
            avatars_->observe(voter.id, voter.avatar);
        }
    }
}

bool message_model::apply_update(message_data& current, message_data const& update)
{
    if (!merge_update(current, update))
    {
        return false;
    }
    if (current.deleted || (current.poll && (current.poll->closed || current.poll->selection)))
    {
        poll_drafts_.remove(current.id);
    }
    return true;
}

void message_model::merge_messages(QList<message_data> page)
{
    page.removeIf([this](message_data const& message) { return message.conversation != conversation_; });
    Q_ASSERT(std::ranges::is_sorted(page, {}, &message_data::id));
    QSet<qint64> quote_sources;
    for (auto& message : page)
    {
        reconcile_page_row(message);
        observe_avatars(message);
        if (message.deleted && images_)
        {
            images_->remove(message.conversation, message.id);
        }
        if (message.deleted || message.edited_at)
        {
            quote_sources.insert(message.id);
        }
    }
    end_page();
    for (auto& message : page)
    {
        merge_reply(message.reply, messages_);
        merge_reply(message.reply, page);
    }

    QSet<qint64> changed;
    QSet<qint64> layout_neighbours;
    int next_row = 0;
    for (int i = 0; i < page.size();)
    {
        auto const found = std::ranges::lower_bound(messages_.cbegin() + next_row, messages_.cend(), page[i].id, {}, &message_data::id);
        const int row = found - messages_.cbegin();
        if (found != messages_.cend() && found->id == page[i].id)
        {
            if (apply_update(messages_[row], page[i]))
            {
                changed.insert(page[i].id);
            }
            ++i;
            next_row = row + 1;
            continue;
        }

        const int first = i++;
        if (found == messages_.cend())
        {
            i = page.size();
        }
        else
        {
            while (i < page.size() && page[i].id < found->id)
            {
                ++i;
            }
            layout_neighbours.insert(found->id);
        }
        if (row > 0)
        {
            layout_neighbours.insert(messages_[row - 1].id);
        }
        const int count = i - first;
        beginInsertRows({}, row, row + count - 1);
        messages_.insert(row, count, message_data{});
        std::move(page.begin() + first, page.begin() + i, messages_.begin() + row);
        endInsertRows();
        next_row = row + count;
    }

    if (!quote_sources.isEmpty())
    {
        for (int row = 0; row < messages_.size(); ++row)
        {
            auto& reply = messages_[row].reply;
            if (quote_sources.contains(reply.id))
            {
                auto source = message_index(reply.id);
                if (source.isValid() && update_quote(reply, messages_.at(source.row())) && !changed.contains(messages_[row].id))
                {
                    emit dataChanged(index(row), index(row), {kReplyTextRole, kReplyTargetRole, Qt::AccessibleTextRole});
                }
            }
        }
    }
    for (auto id : changed)
    {
        auto row = message_index(id);
        emit dataChanged(row, row);
    }
    layout_neighbours.subtract(changed);
    for (auto id : layout_neighbours)
    {
        auto row = message_index(id);
        emit dataChanged(row, row, {Qt::SizeHintRole});
    }
}

bool message_model::add_message(message_data message)
{
    if (message.conversation != conversation_)
    {
        return false;
    }
    observe_avatars(message);
    reconcile_page_row(message);
    auto const position = std::ranges::lower_bound(messages_.cbegin(), messages_.cend(), message.id, {}, &message_data::id);
    if (position != messages_.cend() && position->id == message.id)
    {
        return false;
    }
    merge_reply(message.reply, messages_);
    const int row = position - messages_.cbegin();
    beginInsertRows({}, row, row);
    messages_.insert(row, std::move(message));
    endInsertRows();
    return true;
}

void message_model::update_message(message_data const& message)
{
    if (message.deleted)
    {
        poll_drafts_.remove(message.id);
        if (images_)
        {
            images_->remove(message.conversation, message.id);
        }
    }
    if (message.conversation != conversation_)
    {
        return;
    }
    if (page_changes_ && (message.deleted || message.edited_at))
    {
        auto& change = (*page_changes_)[message.id];
        if (!change.id)
        {
            change.id = message.id;
            change.from = message.from;
            change.username = message.username;
        }
        merge_update(change, message);
    }
    observe_avatars(message);
    const auto own = message_index(message.id);
    if (own.isValid() && apply_update(messages_[own.row()], message))
    {
        emit dataChanged(own, own);
    }
    if (message.deleted || message.edited_at)
    {
        for (int row = 0; row < messages_.size(); ++row)
        {
            if (update_quote(messages_[row].reply, message))
            {
                emit dataChanged(index(row), index(row), {kReplyTextRole, kReplyTargetRole, Qt::AccessibleTextRole});
            }
        }
    }
}

void message_model::set_poll_draft(qint64 id, qint64 choices)
{
    if (choices)
    {
        poll_drafts_.insert(id, choices);
    }
    else
    {
        poll_drafts_.remove(id);
    }
    auto ix = message_index(id);
    if (ix.isValid())
    {
        emit dataChanged(ix, ix, {kPollDraftRole});
    }
}

void message_model::set_poll_pending(qint64 message, bool pending)
{
    if (pending)
    {
        pending_polls_.insert(message);
    }
    else
    {
        pending_polls_.remove(message);
    }
    if (auto row = message_index(message); row.isValid())
    {
        emit dataChanged(row, row, {kPollPendingRole});
    }
}

void message_model::clear_poll_requests()
{
    for (auto id : std::exchange(pending_polls_, {}))
    {
        set_poll_pending(id, false);
    }
}

void message_model::set_poll(qint64 message, chat::poll_summary const& summary)
{
    auto it = std::ranges::lower_bound(messages_, message, {}, &message_data::id);
    if (it == messages_.end() || it->id != message)
    {
        if (page_changes_)
        {
            merge_poll((*page_changes_)[message], summary);
        }
        return;
    }
    if (merge_poll(*it, summary))
    {
        if (summary.closed || summary.selection)
        {
            poll_drafts_.remove(message);
        }
        if (avatars_)
        {
            for (const auto& voter : summary.recent)
            {
                avatars_->observe(voter.id, voter.avatar);
            }
        }
        auto row = index(static_cast<int>(it - messages_.begin()), 0);
        emit dataChanged(row, row, {kPollRole, Qt::AccessibleTextRole});
    }
}

bool message_model::set_reactions(qint64 message, qint64 revision, QList<reaction_data> reactions)
{
    for (int row = 0; row < messages_.size(); ++row)
    {
        auto& current = messages_[row];
        if (current.id == message)
        {
            if (!current.deleted && revision > current.reaction_revision)
            {
                current.reaction_revision = revision;
                current.reactions = std::move(reactions);
                emit dataChanged(index(row, 0), index(row, 0), {kReactionsRole, kOwnReactionRole, Qt::AccessibleTextRole});
            }
            return true;
        }
    }
    if (page_changes_)
    {
        auto& change = (*page_changes_)[message];
        if (!change.deleted && revision > change.reaction_revision)
        {
            change.reaction_revision = revision;
            change.reactions = std::move(reactions);
        }
        return true;
    }
    return false;
}

void message_model::set_read_message(qint64 user, qint64 message)
{
    auto const before = read_positions_.value(user);
    if (message <= before)
    {
        return;
    }

    if (user == self_user_)
    {
        read_positions_.insert(user, message);
        return;
    }
    const auto previous = read_positions_;
    read_positions_.insert(user, message);
    if (!group() || std::ranges::find(members_, user, &member_data::id) != members_.end())
    {
        notify_read_changes(previous, members_, before, message);
        if (group())
        {
            emit readers_changed();
        }
    }
}

void message_model::set_self_user(qint64 user) { self_user_ = user; }

void message_model::set_read_positions(read_positions positions)
{
    const auto previous = read_positions_;
    bool peer_changed = false;
    for (auto it = positions.cbegin(); it != positions.cend(); ++it)
    {
        if (it.value() > read_positions_.value(it.key()))
        {
            read_positions_.insert(it.key(), it.value());
            peer_changed |= it.key() != self_user_;
        }
    }
    if (peer_changed)
    {
        notify_read_changes(previous, members_);
        if (group() && !members_.isEmpty())
        {
            emit readers_changed();
        }
    }
}

void message_model::notify_read_changes(read_positions const& previous, QList<member_data> const& previous_members, qint64 after, qint64 through)
{
    const bool menu_changed = group() && previous_members.isEmpty() != members_.isEmpty();
    if (group() && previous_members.isEmpty() && members_.isEmpty())
    {
        return;
    }
    auto const first = std::ranges::upper_bound(messages_.cbegin(), messages_.cend(), after, {}, &message_data::id);
    auto const last = std::ranges::upper_bound(first, messages_.cend(), through, {}, &message_data::id);
    int start = -1;
    auto flush = [&](int row)
    {
        if (start >= 0)
        {
            emit dataChanged(index(start), index(row - 1), {kReadRole, kReadMembersRole, Qt::AccessibleTextRole});
            start = -1;
        }
    };
    for (auto it = first; it != last; ++it)
    {
        const int row = it - messages_.cbegin();
        const bool changed = it->from == self_user_ && !it->deleted &&
                             (menu_changed || receipt_read(group(), self_user_, it->id, previous, previous_members) !=
                                                  receipt_read(group(), self_user_, it->id, read_positions_, members_));
        if (!changed)
        {
            flush(row);
        }
        else if (start < 0)
        {
            start = row;
        }
    }
    flush(last - messages_.cbegin());
}

void message_model::update_author(qint64 user, QString const& name)
{
    for (int i = 0; i < messages_.size(); ++i)
    {
        auto& m = messages_[i];
        if (m.from != user && m.reply.from != user && m.forwarded_user != user)
        {
            continue;
        }
        if (m.from == user)
        {
            m.username = name;
        }
        if (m.reply.from == user)
        {
            m.reply.username = name;
        }
        if (m.forwarded_user == user)
        {
            m.forwarded_from = name;
        }
        emit dataChanged(index(i, 0), index(i, 0), {kSenderNameRole, kReplyTextRole, kForwardedFromRole, Qt::AccessibleTextRole});
    }
}

void message_model::update_member_nickname(qint64 user, QString const& nickname)
{
    auto it = std::ranges::find(members_, user, &member_data::id);
    if (it != members_.end())
    {
        it->nickname = nickname;
    }
}

void message_model::set_members(QList<member_data> members)
{
    if (members == members_)
    {
        return;
    }
    const auto previous = std::move(members_);
    members_ = std::move(members);
    if (!std::ranges::equal(previous,
                            members_,
                            [](auto const& first, auto const& second)
                            { return first.id == second.id && first.joined_message_id == second.joined_message_id; }))
    {
        notify_read_changes(read_positions_, previous);
    }
    emit readers_changed();
}

QList<member_data> message_model::read_members(qint64 message) const
{
    QList<member_data> result;
    if (group())
    {
        for (auto const& member : members_)
        {
            if (member_read(member, self_user_, message, read_positions_))
            {
                result.push_back(member);
            }
        }
    }
    return result;
}

qint64 message_model::first_message_id() const { return messages_.isEmpty() ? 0 : messages_.front().id; }

qint64 message_model::last_message_id() const { return messages_.isEmpty() ? 0 : messages_.back().id; }
