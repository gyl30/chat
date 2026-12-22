#include "read_details_dialog.hpp"

#include <QListWidget>
#include <QScrollBar>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "message_model.hpp"
#include "theme.hpp"
#include "user_delegate.hpp"

read_details_dialog::read_details_dialog(
    message_model& messages, avatar_cache& avatars, qint64 message, std::function<bool()> conversation_active, QWidget* parent)
    : QDialog(parent), messages_(messages), avatars_(avatars), message_(message), conversation_active_(std::move(conversation_active))
{
    setObjectName(QStringLiteral("readDetailsDialog"));
    setWindowTitle(QStringLiteral("已读成员"));
    resize(chat_theme::metrics().dialog.medium_width, 360);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    layout->setContentsMargins(chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    list_ = new QListWidget(this);
    list_->setObjectName(QStringLiteral("readMembersList"));
    list_->setAccessibleName(QStringLiteral("已读成员"));
    list_->setItemDelegate(new user_delegate(list_));
    list_->setUniformItemSizes(true);
    list_->setFrameShape(QFrame::NoFrame);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->setMouseTracking(true);
    layout->addWidget(list_);

    auto const refresh_slot = [this] { refresh(); };
    connect(&messages_, &message_model::readers_changed, this, refresh_slot);
    connect(&messages_,
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const& first, QModelIndex const& last, QList<int> const& roles)
            {
                auto const target = messages_.message_index(message_);
                if (roles.isEmpty() && target.row() >= first.row() && target.row() <= last.row())
                {
                    refresh();
                }
            });
    connect(&messages_, &QAbstractItemModel::modelReset, this, refresh_slot);
    connect(&messages_, &QAbstractItemModel::rowsRemoved, this, refresh_slot);
    connect(&avatars_, &avatar_cache::changed, this, refresh_slot);
}

bool read_details_dialog::refresh()
{
    auto const row = messages_.message_index(message_);
    if (!conversation_active_() || !row.isValid() || row.data(message_model::kDeletedRole).toBool())
    {
        reject();
        return false;
    }
    auto const members = messages_.read_members(message_);
    auto const selected = list_->currentItem() ? list_->currentItem()->data(Qt::UserRole).toLongLong() : 0;
    auto const scroll = list_->verticalScrollBar()->value();
    list_->clear();
    for (auto const& member : members)
    {
        auto* item = new QListWidgetItem(member.display_name(), list_);
        item->setData(Qt::UserRole, member.id);
        item->setData(Qt::StatusTipRole, QStringLiteral("已读"));
        item->setData(Qt::DecorationRole, avatars_.image(member.id));
        if (member.id == selected)
        {
            list_->setCurrentItem(item);
        }
    }
    list_->doItemsLayout();
    list_->verticalScrollBar()->setValue(scroll);
    return true;
}
