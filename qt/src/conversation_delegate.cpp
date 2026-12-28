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

enum class badge_tone
{
    kAccent,
    kMuted
};

QString count_text(qulonglong count) { return count > 99 ? QStringLiteral("99+") : QString::number(count); }

int badge_width(QFont const& font, QString const& text)
{
    return std::max(chat_theme::metrics().conversation.unread_height,
                    QFontMetrics(font).horizontalAdvance(text) + 2 * chat_theme::metrics().conversation.unread_padding);
}

void paint_badge(QPainter& painter, QRect const& area, QFont const& font, QString const& text, badge_tone tone, bool selected)
{
    auto const muted = tone == badge_tone::kMuted;
    auto background = themed(muted ? "border_strong" : "accent");
    auto foreground = themed("on_accent");
    if (selected && theme_manager::instance().is_dark())
    {
        background = themed("text");
        foreground = themed("selected");
    }
    else if (selected && muted)
    {
        background = themed("text_secondary");
    }
    painter.setFont(font);
    painter.setPen(Qt::NoPen);
    painter.setBrush(background);
    painter.drawRoundedRect(area, area.height() / 2.0, area.height() / 2.0);
    painter.setPen(foreground);
    painter.drawText(area, Qt::AlignCenter, text);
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
        shifted.rect.setTop(option.rect.top() + chat_theme::metrics().conversation.section_gap);
    }
    return shifted;
}

void conversation_delegate::paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    if (index.row() == section_row_)
    {
        auto const y = option.rect.top() + chat_theme::metrics().conversation.section_gap / 2;
        painter->fillRect(QRect(option.rect.left(), y, option.rect.width(), 1), themed("border"));
    }
    paint_row(painter, row_option(option, index), index);
}

void conversation_delegate::paint_row(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    if (index.data(conversation_model::kFolderHeaderRole).toBool())
    {
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        auto const row = option.rect;
        if (option.state & (QStyle::State_MouseOver | QStyle::State_HasFocus))
        {
            painter->fillRect(row, themed("surface"));
        }
        QRect arrow(option.rect.left() + chat_theme::metrics().conversation.left + (chat_theme::metrics().conversation.avatar - 16) / 2,
                    row.center().y() - 7,
                    16,
                    16);
        (index.data(conversation_model::kCollapsedRole).toBool() ? collapsed_ : expanded_).paint(painter, arrow);
        auto label = row.adjusted(arrow.right() + 7 - row.left(), 0, -8, 0);
        painter->setFont(option.font);
        painter->setPen(themed("text_secondary"));
        if (auto const unread = index.data(conversation_model::kUnreadRole).toULongLong())
        {
            auto const font = chat_font(option.font, chat_theme::metrics().font.small, true);
            auto const text = count_text(unread);
            auto const width = badge_width(font, text);
            QRect const area(row.right() - chat_theme::metrics().conversation.right + 1 - width,
                             row.top() + (row.height() - chat_theme::metrics().conversation.unread_height) / 2,
                             width,
                             chat_theme::metrics().conversation.unread_height);
            painter->save();
            paint_badge(*painter, area, font, text, badge_tone::kAccent, false);
            painter->restore();
            label.setRight(area.left() - 8);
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

    QRect avatar_rect(rect.left() + chat_theme::metrics().conversation.left,
                      rect.top() + chat_theme::metrics().conversation.avatar_top(),
                      chat_theme::metrics().conversation.avatar,
                      chat_theme::metrics().conversation.avatar);
    const auto key = group ? -index.data(conversation_model::kAvatarKeyRole).toLongLong() : 0;
    paint_avatar(*painter, avatar_rect, index.data(conversation_model::kAvatarNameRole).toString(), 17, index.data(Qt::DecorationRole).value<QPixmap>(), key);
    if (online)
    {
        painter->setPen(QPen(themed(background), 2));
        painter->setBrush(themed("online"));
        painter->drawEllipse(QPointF(avatar_rect.right() - 3, avatar_rect.bottom() - 3), 5, 5);
    }

    auto const content_left = rect.left() + chat_theme::metrics().conversation.text_left;
    auto const content_right = rect.right() - chat_theme::metrics().conversation.right + 1;

    QFont const date_font = chat_font(option.font, chat_theme::metrics().font.small);
    painter->setFont(date_font);
    auto const date = timestamp_text(last_timestamp);
    auto const date_width = date.isEmpty() ? 0 : QFontMetrics(date_font).horizontalAdvance(date);
    if (!date.isEmpty())
    {
        painter->setPen(themed("text_muted"));
        QRect date_rect(
            content_right - date_width, rect.top() + chat_theme::metrics().conversation.name_top, date_width, QFontMetrics(date_font).height());
        painter->drawText(date_rect, Qt::AlignRight | Qt::AlignVCenter, date);
    }

    QFont const username_font = chat_font(option.font, chat_theme::metrics().font.title, true);
    painter->setFont(username_font);
    painter->setPen(themed("text"));
    auto name_right = content_right - (date_width > 0 ? date_width + 8 : 0);
    auto paint_status = [&](QIcon const& icon)
    {
        auto const side = chat_theme::metrics().conversation.status_icon;
        QRect area(name_right - side,
                   rect.top() + chat_theme::metrics().conversation.name_top + (QFontMetrics(username_font).height() - side) / 2,
                   side,
                   side);
        icon.paint(painter, area);
        name_right -= side + 3;
    };
    if (muted)
    {
        paint_status(mute_);
    }
    if (pinned)
    {
        paint_status(pin_);
    }
    QRect username_rect(content_left,
                        rect.top() + chat_theme::metrics().conversation.name_top,
                        std::max(0, name_right - content_left),
                        QFontMetrics(username_font).height());
    auto const name_padding =
        std::max(0, (chat_theme::metrics().conversation.preview_top - chat_theme::metrics().conversation.name_top - username_rect.height()) / 2);
    username_rect.adjust(0, -name_padding, 0, name_padding);
    paint_emoji_line(*painter, username_rect, username, username_font, themed("text"));

    QFont const preview_font = chat_font(option.font, chat_theme::metrics().font.meta);
    painter->setFont(preview_font);
    painter->setPen(themed("text_muted"));

    QFont const badge_font = chat_font(option.font, chat_theme::metrics().font.small, true);
    std::vector<QString> badges;
    if (unread > 0 && index.data(conversation_model::kUnreadMentionRole).toBool())
    {
        badges.push_back(QStringLiteral("@"));
    }
    if (unread > 0)
    {
        badges.push_back(count_text(unread));
    }
    else if (index.data(conversation_model::kMarkedRole).toBool())
    {
        badges.push_back(QStringLiteral("•"));
    }
    std::vector<int> badge_widths;
    auto badges_width = 0;
    for (auto const& text : badges)
    {
        badges_width += (badges_width > 0 ? chat_theme::metrics().conversation.unread_gap : 0);
        badge_widths.push_back(badge_width(badge_font, text));
        badges_width += badge_widths.back();
    }

    auto const preview_right = content_right - (badges_width > 0 ? badges_width + 8 : 0);
    QRect preview_rect(content_left,
                       rect.top() + chat_theme::metrics().conversation.preview_top,
                       std::max(0, preview_right - content_left),
                       QFontMetrics(preview_font).height());
    auto const preview_padding = std::max(0,
                                          (chat_theme::metrics().conversation.row_height - chat_theme::metrics().conversation.preview_top -
                                           chat_theme::metrics().conversation.avatar_top() - preview_rect.height()) /
                                              2);
    preview_rect.adjust(0, -preview_padding, 0, preview_padding);
    paint_emoji_line(*painter, preview_rect, last_text, preview_font, themed("text_muted"));

    auto badge_left = content_right - badges_width;
    for (std::size_t i = 0; i < badges.size(); ++i)
    {
        QRect const area(badge_left,
                         rect.top() + chat_theme::metrics().conversation.preview_top,
                         badge_widths[i],
                         chat_theme::metrics().conversation.unread_height);
        badge_left += badge_widths[i] + chat_theme::metrics().conversation.unread_gap;
        paint_badge(*painter, area, badge_font, badges[i], muted ? badge_tone::kMuted : badge_tone::kAccent, state.testFlag(QStyle::State_Selected));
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
    return {314, chat_theme::metrics().conversation.row_height + (index.row() == section_row_ ? chat_theme::metrics().conversation.section_gap : 0)};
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
    QRect avatar_rect(row.left() + chat_theme::metrics().conversation.left,
                      row.top() + chat_theme::metrics().conversation.avatar_top(),
                      chat_theme::metrics().conversation.avatar,
                      chat_theme::metrics().conversation.avatar);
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
