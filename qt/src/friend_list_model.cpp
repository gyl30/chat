#include "icons.hpp"
#include <chat/text.hpp>
#include "theme_manager.hpp"
#include <QPainter>
#include <QMouseEvent>
#include "friend_list_model.hpp"

#include <algorithm>
#include <QMimeData>
#include <QSettings>

namespace
{
class dragged_friend final : public QMimeData
{
   public:
    explicit dragged_friend(QModelIndex index) : source_(index)
    {
        setData("application/x-chat-friend", QByteArray::number(index.data(user_model::kIdRole).toLongLong()));
    }
    QPersistentModelIndex source_;
};
}

friend_list_model::friend_list_model(user_model& users) : QAbstractListModel(&users), users_(users)
{
    connect(&users, &user_model::modelReset, this, &friend_list_model::rebuild);
    connect(&users,
            &user_model::dataChanged,
            this,
            [this](QModelIndex first, QModelIndex last, QList<int> const& roles)
            {
                for (int i = 0; i < rows_.size(); ++i)
                {
                    if (rows_[i].source >= first.row() && rows_[i].source <= last.row())
                    {
                        emit dataChanged(index(i), index(i), roles);
                    }
                }
            });
    rebuild();
}

int friend_list_model::rowCount(QModelIndex const& parent) const { return parent.isValid() ? 0 : rows_.size(); }

QModelIndex friend_list_model::source_index(QModelIndex const& ix) const
{
    return ix.model() == this ? users_.index(rows_.at(ix.row()).source, 0) : QModelIndex{};
}

QVariant friend_list_model::data(QModelIndex const& ix, int role) const
{
    if (!ix.isValid())
    {
        return {};
    }
    auto const& row = rows_[ix.row()];
    if (row.source >= 0)
    {
        return users_.index(row.source, 0).data(role);
    }
    auto const& group = groups_[row.group];
    switch (role)
    {
        case kHeaderRole:
            return true;
        case user_model::kFriendGroupRole:
            return group;
        case Qt::DisplayRole:
            return group.isEmpty() ? QString::fromUtf8(chat::kDefaultFriendGroup.data(), static_cast<qsizetype>(chat::kDefaultFriendGroup.size()))
                                   : group;
        case kCollapsedRole:
            return query_.isEmpty() && collapsed_.contains(group);
        case kCountRole:
            return row.count;
        default:
            return {};
    }
}

void friend_list_model::rebuild()
{
    beginResetModel();
    rows_.clear();
    QHash<QString, QList<int>> by_group;
    for (int i = 0; i < users_.rowCount(); ++i)
    {
        auto ix = users_.index(i, 0);
        if (query_.isEmpty() || ix.data(user_model::kSearchRole).toString().contains(query_, Qt::CaseInsensitive))
        {
            by_group[ix.data(user_model::kFriendGroupRole).toString()].append(i);
        }
    }
    for (int g = 0; g < groups_.size(); ++g)
    {
        auto members = by_group.take(groups_[g]);
        if (!query_.isEmpty() && members.isEmpty())
        {
            continue;
        }
        rows_.append({g, -1, int(members.size())});
        if (query_.isEmpty() && collapsed_.contains(groups_[g]))
        {
            continue;
        }
        std::sort(
            members.begin(),
            members.end(),
            [this](int a, int b)
            { return QString::localeAwareCompare(users_.user_at(users_.index(a, 0))->username, users_.user_at(users_.index(b, 0))->username) < 0; });
        for (int i : members)
        {
            rows_.append({g, i, 0});
        }
    }
    endResetModel();
}

void friend_list_model::set_account(QString key)
{
    settings_key_ = std::move(key);
    collapsed_ = QSettings().value(settings_key_).toStringList();
    groups_ = {QString{}};
    query_.clear();
    rebuild();
}

void friend_list_model::set_groups(QStringList const& groups)
{
    groups_ = {QString{}};
    groups_ += groups;
    if (collapsed_.removeIf([this](QString const& name) { return !groups_.contains(name); }))
    {
        QSettings().setValue(settings_key_, collapsed_);
    }
    rebuild();
}

void friend_list_model::set_query(QString const& query)
{
    if (query_ != query)
    {
        query_ = query;
        rebuild();
    }
}

void friend_list_model::toggle(QModelIndex const& ix)
{
    if (!ix.data(kHeaderRole).toBool() || !query_.isEmpty())
    {
        return;
    }
    QString group = ix.data(user_model::kFriendGroupRole).toString();
    if (!collapsed_.removeOne(group))
    {
        collapsed_.append(group);
    }
    QSettings().setValue(settings_key_, collapsed_);
    rebuild();
}

Qt::ItemFlags friend_list_model::flags(QModelIndex const& ix) const
{
    if (!ix.isValid())
    {
        return Qt::NoItemFlags;
    }
    return QAbstractListModel::flags(ix) | (ix.data(kHeaderRole).toBool() ? Qt::ItemIsDropEnabled : Qt::ItemIsDragEnabled);
}

QStringList friend_list_model::mimeTypes() const { return {QStringLiteral("application/x-chat-friend")}; }

QMimeData* friend_list_model::mimeData(QModelIndexList const& indexes) const
{
    if (indexes.size() != 1 || !source_index(indexes.front()).isValid())
    {
        return nullptr;
    }
    return new dragged_friend(indexes.front());
}

bool friend_list_model::canDropMimeData(QMimeData const* data, Qt::DropAction action, int row, int, QModelIndex const& parent) const
{
    auto const* drag = dynamic_cast<dragged_friend const*>(data);
    return action == Qt::CopyAction && row == -1 && parent.data(kHeaderRole).toBool() && drag && drag->source_.model() == this &&
           drag->source_.data(user_model::kFriendGroupRole) != parent.data(user_model::kFriendGroupRole);
}

bool friend_list_model::dropMimeData(QMimeData const* data, Qt::DropAction action, int row, int column, QModelIndex const& parent)
{
    if (!canDropMimeData(data, action, row, column, parent))
    {
        return false;
    }
    auto const* drag = static_cast<dragged_friend const*>(data);
    emit move_requested(drag->source_.data(user_model::kIdRole).toLongLong(), parent.data(user_model::kFriendGroupRole).toString());
    return true;
}

void friend_list_delegate::paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    if (!index.data(friend_list_model::kHeaderRole).toBool())
    {
        user_delegate::paint(painter, option, index);
        return;
    }
    painter->save();
    auto row = option.rect;
    if (option.state.testFlag(QStyle::State_MouseOver))
    {
        painter->fillRect(row, themed("canvas_hover"));
    }
    if (option.state.testFlag(QStyle::State_HasFocus))
    {
        painter->setPen(themed("focus"));
        painter->drawRect(row.adjusted(0, 0, -1, -1));
    }
    auto color = themed("text_secondary");
    svg_icon(index.data(friend_list_model::kCollapsedRole).toBool() ? u"chevron-right" : u"chevron-down", color, {16, 16})
        .paint(painter, {row.left() + 12, row.center().y() - 7, 16, 16});
    painter->setPen(color);
    auto label = row.adjusted(36, 0, -16, 0);
    QString count = QString::number(index.data(friend_list_model::kCountRole).toInt());
    painter->drawText(label, Qt::AlignRight | Qt::AlignVCenter, count);
    label.adjust(0, 0, -option.fontMetrics.horizontalAdvance(count) - 12, 0);
    auto font = option.font;
    font.setWeight(QFont::DemiBold);
    painter->setFont(font);
    painter->setPen(themed("text"));
    painter->drawText(label, Qt::AlignLeft | Qt::AlignVCenter, QFontMetrics(font).elidedText(index.data().toString(), Qt::ElideRight, label.width()));
    painter->restore();
}

QSize friend_list_delegate::sizeHint(QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    return index.data(friend_list_model::kHeaderRole).toBool() ? QSize(200, 38) : user_delegate::sizeHint(option, index);
}

bool friend_list_delegate::editorEvent(QEvent* event, QAbstractItemModel* model, QStyleOptionViewItem const& option, QModelIndex const& index)
{
    if (!index.data(friend_list_model::kHeaderRole).toBool())
    {
        return user_delegate::editorEvent(event, model, option, index);
    }
    if (event->type() == QEvent::MouseButtonRelease && static_cast<QMouseEvent*>(event)->button() == Qt::LeftButton)
    {
        emit body_clicked(index);
        return true;
    }
    return false;
}
