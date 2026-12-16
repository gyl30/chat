#include "conversation_delegate.hpp"

#include <vector>
#include "theme_manager.hpp"

#include <algorithm>

#include <QDateTime>
#include <QFont>
#include <QFontMetrics>
#include <QMouseEvent>
#include <QLocale>
#include <QPainter>

#include "avatar.hpp"
#include "conversation_model.hpp"
#include "emoji_text.hpp"
#include "icons.hpp"
#include "theme.hpp"

namespace
{
constexpr int kSectionGap = 9;

QString timestamp_text(qint64 timestamp)
{
    if (timestamp <= 0)
    {
        return {};
    }

    auto const value = QDateTime::fromMSecsSinceEpoch(timestamp).toLocalTime();
    auto const today = QDate::currentDate();
    auto const date = value.date();
    if (date == today)
    {
        return value.toString(QStringLiteral("HH:mm"));
    }
    if (date.daysTo(today) >= 0 && date.daysTo(today) < 7)
    {
        return QLocale(QLocale::Chinese, QLocale::China).dayName(date.dayOfWeek());
    }
    if (date.year() == today.year())
    {
        return QStringLiteral("%1/%2").arg(date.month()).arg(date.day());
    }
    return QStringLiteral("%1/%2/%3").arg(date.year()).arg(date.month()).arg(date.day());
}

}

conversation_delegate::conversation_delegate(QObject* parent) : QStyledItemDelegate(parent)
{
    auto update_icons = [this]
    {
        pin_ = svg_icon(u"pin", themed("text_secondary"), {16, 16});
        expanded_ = svg_icon(u"chevron-down", themed("text_secondary"), {16, 16});
        collapsed_ = svg_icon(u"chevron-right", themed("text_secondary"), {16, 16});
        mute_ = svg_icon(u"bell-off", themed("text_secondary"), {16, 16});
    };
    update_icons();
    connect(&theme_manager::instance(), &theme_manager::changed, this, update_icons);
}

bool conversation_delegate::set_section_row(int row)
{
    if (section_row_ == row)
    {
        return false;
    }
    section_row_ = row;
    return true;
}

QStyleOptionViewItem conversation_delegate::row_option(QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    auto shifted = option;
    if (index.row() == section_row_)
    {
        shifted.rect.setTop(option.rect.top() + kSectionGap);
    }
    return shifted;
}

void conversation_delegate::paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    if (index.row() == section_row_)
    {
        auto const y = option.rect.top() + kSectionGap / 2;
        painter->fillRect(QRect(option.rect.left(), y, option.rect.width(), 1), themed("border"));
    }
    paint_row(painter, row_option(option, index), index);
}

void conversation_delegate::paint_row(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    if (index.data(conversation_model::kFolderHeaderRole).toBool())
    {
        painter->save();
        auto const row = option.rect;
        if (option.state & (QStyle::State_MouseOver | QStyle::State_HasFocus))
        {
            painter->fillRect(row, themed("surface"));
        }
        QRect arrow(option.rect.left() + chat_theme::kDialogLeft + (chat_theme::kDialogAvatarSize - 16) / 2, row.center().y() - 7, 16, 16);
        (index.data(conversation_model::kCollapsedRole).toBool() ? collapsed_ : expanded_).paint(painter, arrow);
        auto label = row.adjusted(arrow.right() + 7 - row.left(), 0, -8, 0);
        painter->setFont(option.font);
        painter->setPen(themed("text_secondary"));
        if (auto const unread = index.data(conversation_model::kUnreadRole).toULongLong())
        {
            auto const badge = unread > 99 ? QStringLiteral("99+") : QString::number(unread);
            painter->drawText(label, Qt::AlignRight | Qt::AlignVCenter, badge);
            label.adjust(0, 0, -option.fontMetrics.horizontalAdvance(badge) - 8, 0);
        }
        painter->drawText(
            label, Qt::AlignLeft | Qt::AlignVCenter, option.fontMetrics.elidedText(index.data().toString(), Qt::ElideRight, label.width()));
        painter->restore();
        return;
    }
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);

    auto const rect = option.rect;
    auto const state = option.state;
    auto const background = state.testFlag(QStyle::State_Selected)    ? "selected"
                            : state.testFlag(QStyle::State_MouseOver) ? "surface"
                                                                      : "chat_sidebar";
    if (option.state & (QStyle::State_Selected | QStyle::State_MouseOver))
    {
        painter->fillRect(rect, themed(background));
    }

    auto const username = index.data(Qt::DisplayRole).toString();
    auto const last_text = index.data(conversation_model::kLastTextRole).toString();
    auto const last_timestamp = index.data(conversation_model::kLastTimestampRole).toLongLong();
    auto const unread = index.data(conversation_model::kUnreadRole).toULongLong();
    auto const group = index.data(conversation_model::kGroupRole).toBool();
    auto const online = index.data(conversation_model::kOnlineRole).toBool();
    auto const muted = index.data(conversation_model::kMutedRole).toBool();
    auto const pinned = index.data(conversation_model::kPinnedRole).toBool();

    QRect avatar_rect(rect.left() + chat_theme::kDialogLeft,
                      rect.top() + chat_theme::kDialogAvatarTop,
                      chat_theme::kDialogAvatarSize,
                      chat_theme::kDialogAvatarSize);
    const auto key = group ? -index.data(conversation_model::kAvatarKeyRole).toLongLong() : 0;
    paint_avatar(*painter, avatar_rect, username, 17, index.data(Qt::DecorationRole).value<QPixmap>(), key);
    if (online)
    {
        painter->setPen(QPen(themed(background), 2));
        painter->setBrush(themed("online"));
        painter->drawEllipse(QPointF(avatar_rect.right() - 3, avatar_rect.bottom() - 3), 5, 5);
    }

    auto const content_left = rect.left() + chat_theme::kDialogTextLeft;
    auto const content_right = rect.right() - chat_theme::kDialogRight + 1;

    QFont date_font = option.font;
    date_font.setPixelSize(12);
    painter->setFont(date_font);
    auto const date = timestamp_text(last_timestamp);
    auto const date_width = date.isEmpty() ? 0 : QFontMetrics(date_font).horizontalAdvance(date);
    if (!date.isEmpty())
    {
        painter->setPen(themed("text_muted"));
        QRect date_rect(content_right - date_width, rect.top() + chat_theme::kDialogNameTop, date_width, QFontMetrics(date_font).height());
        painter->drawText(date_rect, Qt::AlignRight | Qt::AlignVCenter, date);
    }

    QFont username_font = option.font;
    username_font.setBold(true);
    username_font.setPixelSize(15);
    painter->setFont(username_font);
    painter->setPen(themed("text"));
    auto name_right = content_right - (date_width > 0 ? date_width + 8 : 0);
    auto paint_status = [&](QIcon const& icon)
    {
        constexpr int kSide = 14;
        QRect area(name_right - kSide, rect.top() + chat_theme::kDialogNameTop + (QFontMetrics(username_font).height() - kSide) / 2, kSide, kSide);
        icon.paint(painter, area);
        name_right -= kSide + 3;
    };
    if (muted)
    {
        paint_status(mute_);
    }
    if (pinned)
    {
        paint_status(pin_);
    }
    QRect username_rect(
        content_left, rect.top() + chat_theme::kDialogNameTop, std::max(0, name_right - content_left), QFontMetrics(username_font).height());
    auto const name_padding = std::max(0, (chat_theme::kDialogPreviewTop - chat_theme::kDialogNameTop - username_rect.height()) / 2);
    username_rect.adjust(0, -name_padding, 0, name_padding);
    paint_emoji_line(*painter, username_rect, username, username_font, themed("text"));

    QFont preview_font = option.font;
    preview_font.setPixelSize(13);
    painter->setFont(preview_font);
    painter->setPen(themed("text_muted"));

    QFont badge_font = option.font;
    badge_font.setBold(true);
    badge_font.setPixelSize(11);
    std::vector<QString> badges;
    if (unread > 0 && index.data(conversation_model::kUnreadMentionRole).toBool())
    {
        badges.push_back(QStringLiteral("@"));
    }
    if (unread > 0)
    {
        badges.push_back(unread > 99 ? QStringLiteral("99+") : QString::number(unread));
    }
    else if (index.data(conversation_model::kMarkedRole).toBool())
    {
        badges.push_back(QStringLiteral("•"));
    }
    std::vector<int> badge_widths;
    auto badge_width = 0;
    for (auto const& text : badges)
    {
        badge_widths.push_back(std::max(chat_theme::kDialogUnreadHeight, QFontMetrics(badge_font).horizontalAdvance(text) + 10));
        badge_width += badge_widths.back() + (badge_width > 0 ? 4 : 0);
    }

    auto const preview_right = content_right - (badge_width > 0 ? badge_width + 8 : 0);
    QRect preview_rect(
        content_left, rect.top() + chat_theme::kDialogPreviewTop, std::max(0, preview_right - content_left), QFontMetrics(preview_font).height());
    auto const preview_padding =
        std::max(0, (chat_theme::kDialogRowHeight - chat_theme::kDialogPreviewTop - chat_theme::kDialogAvatarTop - preview_rect.height()) / 2);
    preview_rect.adjust(0, -preview_padding, 0, preview_padding);
    paint_emoji_line(*painter, preview_rect, last_text, preview_font, themed("text_muted"));

    painter->setFont(badge_font);
    painter->setPen(Qt::NoPen);
    auto badge_left = content_right - badge_width;
    for (std::size_t i = 0; i < badges.size(); ++i)
    {
        QRect badge_rect(badge_left, rect.top() + chat_theme::kDialogPreviewTop, badge_widths[i], chat_theme::kDialogUnreadHeight);
        badge_left += badge_widths[i] + 4;
        painter->setPen(Qt::NoPen);
        painter->setBrush(muted ? themed("accent_disabled") : theme_manager::instance().highlight());
        painter->drawRoundedRect(badge_rect, chat_theme::kDialogUnreadHeight / 2.0, chat_theme::kDialogUnreadHeight / 2.0);
        painter->setPen(muted ? themed("text") : themed("badge_text"));
        painter->drawText(badge_rect, Qt::AlignCenter, badges[i]);
    }

    if (state.testFlag(QStyle::State_HasFocus) && !state.testFlag(QStyle::State_Selected))
    {
        painter->setPen(QPen(themed("focus"), 1));
        painter->setBrush(Qt::NoBrush);
        painter->drawRect(rect.adjusted(0, 0, -1, -1));
    }
    painter->restore();
}

QSize conversation_delegate::sizeHint(QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    (void)option;
    if (index.data(conversation_model::kFolderHeaderRole).toBool())
    {
        return {314, 42};
    }
    return {314, chat_theme::kDialogRowHeight + (index.row() == section_row_ ? kSectionGap : 0)};
}

bool conversation_delegate::editorEvent(QEvent* event, QAbstractItemModel* model, QStyleOptionViewItem const& option, QModelIndex const& index)
{
    (void)model;
    if (event->type() != QEvent::MouseButtonRelease)
    {
        return false;
    }

    auto const* mouse = static_cast<QMouseEvent*>(event);
    if (mouse->button() != Qt::LeftButton)
    {
        return false;
    }

    auto const row = row_option(option, index).rect;
    if (row.top() > mouse->position().toPoint().y())
    {
        return true;
    }
    QRect avatar_rect(
        row.left() + chat_theme::kDialogLeft, row.top() + chat_theme::kDialogAvatarTop, chat_theme::kDialogAvatarSize, chat_theme::kDialogAvatarSize);
    if (!index.data(conversation_model::kFolderHeaderRole).toBool() && avatar_rect.contains(mouse->position().toPoint()))
    {
        emit avatar_clicked(index);
    }
    else
    {
        emit body_clicked(index);
    }
    return true;
}
