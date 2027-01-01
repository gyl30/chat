#include "message_delegate.hpp"
#include "message_card.hpp"
#include "file_presentation.hpp"
#include "theme_manager.hpp"
#include "message_links.hpp"
#include "message_markdown.hpp"
#include "message_text.hpp"
#include "voice_presentation.hpp"
#include <QAbstractTextDocumentLayout>
#include <QHelpEvent>
#include <QToolTip>
#include <QDesktopServices>
#include <QApplication>

#include <algorithm>
#include <array>
#include <memory>

#include <QAbstractItemView>
#include <QDateTime>
#include <QFont>
#include <QFontMetrics>
#include <QMouseEvent>
#include <QPainter>
#include <QPainterPath>
#include <QRegularExpression>
#include <QTextBlock>
#include <QTextCursor>
#include <QTextLayout>
#include <QtMath>

#include "avatar.hpp"
#include "emoji_text.hpp"
#include "message_model.hpp"
#include "message_list_view.hpp"
#include "theme.hpp"

namespace
{

constexpr qint64 kGroupInterval = 5 * 60 * 1000;
constexpr qsizetype kPreviewScanLength = 512;

QColor channel_tint(int row)
{
    static constexpr std::array<QRgb, 7> kTints{0x577fa3, 0x9f7951, 0x52897b, 0x8874a3, 0x788954, 0xa3737c, 0x478997};
    auto tint = QColor::fromRgb(kTints[row % kTints.size()]);
    tint.setAlpha(20);
    return tint;
}

bool outgoing_at(QModelIndex const& index) { return index.data(message_model::kOutgoingRole).toBool(); }

qint64 timestamp_at(QModelIndex const& index) { return index.data(message_model::kTimestampRole).toLongLong(); }

QDate local_date(QModelIndex const& index)
{
    auto const timestamp = timestamp_at(index);
    if (timestamp <= 0)
    {
        return {};
    }
    return QDateTime::fromMSecsSinceEpoch(timestamp).toLocalTime().date();
}

bool same_group(QModelIndex const& lhs, QModelIndex const& rhs)
{
    if (!lhs.isValid() || !rhs.isValid() || rhs.data(message_model::kUnreadBoundaryRole).toBool() || outgoing_at(lhs) != outgoing_at(rhs) ||
        lhs.data(message_model::kFromRole) != rhs.data(message_model::kFromRole))
    {
        return false;
    }

    auto const lhs_timestamp = timestamp_at(lhs);
    auto const rhs_timestamp = timestamp_at(rhs);
    return lhs_timestamp > 0 && rhs_timestamp >= lhs_timestamp && local_date(lhs) == local_date(rhs) &&
           rhs_timestamp - lhs_timestamp <= kGroupInterval;
}

bool starts_group(QModelIndex const& index) { return index.row() == 0 || !same_group(index.sibling(index.row() - 1, index.column()), index); }

bool ends_group(QModelIndex const& index) { return !same_group(index, index.sibling(index.row() + 1, index.column())); }

bool starts_day(QModelIndex const& index)
{
    if (index.row() == 0)
    {
        return true;
    }

    auto const date = local_date(index);
    auto const previous = local_date(index.sibling(index.row() - 1, index.column()));
    return date.isValid() && date != previous;
}

QString date_text(QModelIndex const& index)
{
    auto const date = local_date(index);
    if (!date.isValid())
    {
        return {};
    }

    auto const today = QDate::currentDate();
    if (date == today)
    {
        return QStringLiteral("今天");
    }
    if (date == today.addDays(-1))
    {
        return QStringLiteral("昨天");
    }
    if (date.year() == today.year())
    {
        return QStringLiteral("%1月%2日").arg(date.month()).arg(date.day());
    }
    return QStringLiteral("%1年%2月%3日").arg(date.year()).arg(date.month()).arg(date.day());
}

QString time_text(QModelIndex const& index)
{
    auto const timestamp = timestamp_at(index);
    return timestamp > 0 ? QDateTime::fromMSecsSinceEpoch(timestamp).toLocalTime().toString(QStringLiteral("HH:mm")) : QString{};
}

QFont time_font(QStyleOptionViewItem const& option) { return chat_font(option.font, chat_theme::metrics().font.small); }

QFont sender_font(QStyleOptionViewItem const& option) { return chat_font(option.font, chat_theme::metrics().font.body, true); }

QFont date_font(QStyleOptionViewItem const& option) { return chat_font(option.font, chat_theme::metrics().font.meta, true); }

QFont meta_font(QStyleOptionViewItem const& option) { return chat_font(option.font, chat_theme::metrics().font.meta); }

int choice_gutter(QStyleOptionViewItem const& option)
{
    const auto* view = qobject_cast<QAbstractItemView const*>(option.widget);
    return view && view->selectionMode() == QAbstractItemView::ExtendedSelection ? 30 : 0;
}

int maximum_bubble_width(QStyleOptionViewItem const& option, int gutter)
{
    auto const width = std::max(320, option.rect.width());
    auto const& sizes = chat_theme::metrics().message;
    auto const reserved = sizes.side_margin * 2 + sizes.avatar_skip;
    return std::max(180, std::min(sizes.max_width, width - reserved - gutter));
}

struct message_layout
{
    QString text;
    QString sender;
    QString sender_label;
    int sender_height = 0;
    QString reply_author;
    QString reply;
    int reply_height = 0;
    QString forward_header;
    int forward_height = 0;
    QString time;
    bool outgoing = false;
    bool show_avatar = false;
    bool read = false;
    bool day_start = false;
    bool group_start = false;
    bool group_end = false;
    int metadata_top = 0;
    message_model::send_state delivery = message_model::kSent;
    int text_width = 0;
    int text_height = 0;
    int time_width = 0;
    int time_height = 0;
    int receipt_width = 0;
    int bubble_width = 0;
    int bubble_height = 0;
    int gutter = 0;
    int day_height = 0;
    int unread_height = 0;
    int top_margin = 0;
    int band_height = 0;
    int padding_x = chat_theme::metrics().message.padding_horizontal;
    int padding_y = chat_theme::metrics().message.padding_vertical;

    int separator_height() const { return day_height + unread_height + band_height; }
    QList<reaction_data> reactions;
    QList<QRect> reaction_rects;
    int reactions_height = 0;
    QPixmap image;
    QString image_status;
    QString chip;
    QString filename;
    QString file_details;
    file_transfer transfer;
    std::optional<voice_data> voice;
    voice_playback playback;
    int file_width = 0;
    int image_width = 0;
    int image_height = 0;
    std::shared_ptr<message_text> shaped;

    QTextLayout const& plain() const { return shaped->plain; }
    message_markdown* markdown() const { return shaped->markdown.get(); }
    int prefix_height = 0;
    bool bundle = false;
    std::optional<chat::poll_summary> poll;

    QRect bubble_rect(QRect const& row) const
    {
        auto const& sizes = chat_theme::metrics().message;
        auto const margin = band_height ? 0 : sizes.side_margin + sizes.avatar_skip;
        int const x = outgoing ? row.right() - margin - bubble_width + 1 : row.left() + margin + gutter;
        return {x, row.top() + separator_height() + top_margin, bubble_width, bubble_height};
    }

    QRect avatar_rect(QRect const& row) const
    {
        if (!show_avatar)
        {
            return {};
        }
        auto const& sizes = chat_theme::metrics().message;
        auto const x = outgoing ? row.right() - sizes.side_margin - sizes.avatar + 1 : row.left() + sizes.side_margin + gutter;
        return {x, bubble_rect(row).bottom() - sizes.avatar + 1, sizes.avatar, sizes.avatar};
    }

    QRect reaction_rect(QRect const& row, int i) const
    {
        const auto bubble = bubble_rect(row);
        return reaction_rects[i].translated(bubble.left() + padding_x,
                                            bubble.bottom() + 1 - padding_y - reactions_height);
    }

    QRect reply_rect(QRect const& row) const
    {
        const auto bubble = bubble_rect(row);
        return {bubble.left() + padding_x,
                bubble.top() + padding_y + sender_height + forward_height,
                bubble.width() - 2 * padding_x,
                reply_height};
    }

    QPoint text_origin(QRect const& row) const
    {
        return bubble_rect(row).topLeft() +
               QPoint(padding_x,
                      padding_y + sender_height + forward_height + reply_height + image_height);
    }

    QRect chip_rect(QRect const& row, QFontMetrics const& metrics) const
    {
        auto const frame = QRect(text_origin(row).x(), text_origin(row).y() - image_height, image_width, image_height - 8);
        QRect rect(QPoint(), QSize(metrics.horizontalAdvance(chip) + 16, metrics.height() + 6));
        rect.moveBottomLeft(frame.bottomLeft() + QPoint(8, -8));
        return rect;
    }

    int character_at(QPoint local, bool extend) const
    {
        if (markdown())
        {
            local.ry() -= prefix_height;
            if (!extend && (!QRectF(QPointF(), markdown()->size()).contains(local) ||
                            markdown()->code_for_link(QUrl(markdown()->documentLayout()->anchorAt(local))).frame >= 0))
            {
                return -1;
            }
            return markdown()->documentLayout()->hitTest(local, extend ? Qt::FuzzyHit : Qt::ExactHit);
        }
        for (int i = 0; i < plain().lineCount(); ++i)
        {
            const auto line = plain().lineAt(i);
            if (extend ? local.y() < line.y() + line.height() : line.naturalTextRect().contains(local))
            {
                return line.xToCursor(local.x());
            }
        }
        return extend ? int(plain().text().size()) : -1;
    }

    QUrl link_at(QRect const& row, QPoint point, QModelIndex const& index) const
    {
        if (index.data(message_model::kSendStateRole).toInt() != message_model::kSent)
        {
            return {};
        }
        auto local = point - text_origin(row);
        if (markdown())
        {
            return http_message_url(markdown()->documentLayout()->anchorAt(local - QPoint(0, prefix_height)));
        }
        for (int i = 0; i < plain().lineCount(); ++i)
        {
            auto line = plain().lineAt(i);
            if (!line.naturalTextRect().contains(local))
            {
                continue;
            }
            auto character = line.xToCursor(local.x(), QTextLine::CursorOnCharacter);
            for (auto const& range : plain().formats())
            {
                if (range.format.isAnchor() && character >= range.start && character < range.start + range.length)
                {
                    return QUrl(range.format.anchorHref());
                }
            }
            break;
        }
        return {};
    }
};

message_layout calculate_layout(QStyleOptionViewItem const& option, QModelIndex const& index)
{
    message_layout result;
    result.text = index.data(message_model::kTextRole).toString();
    if (auto poll = index.data(message_model::kPollRole); poll.isValid())
    {
        result.poll = poll.value<chat::poll_summary>();
    }
    const bool channel = index.data(message_model::kChannelRole).toBool();
    if (channel)
    {
        result.band_height = QFontMetrics(date_font(option)).height() + 16;
        result.padding_x = 20;
        result.padding_y = 14;
    }
    result.outgoing = !channel && outgoing_at(index);
    result.gutter = choice_gutter(option);
    auto const bubble_max = channel ? std::max(1, option.rect.width() - result.gutter) : maximum_bubble_width(option, result.gutter);
    auto const inner_max = std::max(80, bubble_max - result.padding_x * 2);

    result.filename = index.data(message_model::kAttachmentNameRole).toString();
    if (!result.filename.isEmpty())
    {
        result.transfer = index.data(message_model::kTransferRole).value<file_transfer>();
        result.file_details =
            result.transfer.status.isEmpty() ? file_size(index.data(message_model::kAttachmentSizeRole).toLongLong()) : result.transfer.status;
        result.text.clear();
        auto const type = index.data(message_model::kAttachmentTypeRole).toString();
        if (auto const voice = index.data(message_model::kVoiceRole); voice.isValid())
        {
            result.voice = voice.value<voice_data>();
            result.playback = index.data(message_model::kVoicePlaybackRole).value<voice_playback>();
            result.file_width = voice_row_width(result.voice->duration_ms, inner_max);
        }
        else if (index.data(message_model::kImageStatusRole).isValid() && type.startsWith(QStringLiteral("image/")))
        {
            auto const action = result.transfer.action;
            auto const glyph = action == file_action::kCancel                                       ? QStringLiteral("✕ ")
                               : action == file_action::kDownload || action == file_action::kResume ? QStringLiteral("↓ ")
                                                                                                    : QString{};
            result.chip = glyph + result.file_details;
            result.text = index.data(message_model::kCaptionRole).toString();
        }
        else
        {
            result.file_width = std::min(330, inner_max);
        }
    }
    auto const reply = index.data(message_model::kReplyTextRole).toString();
    if (!reply.isEmpty())
    {
        const auto split = reply.indexOf(u'\n');
        const QFontMetrics name_metrics(sender_font(option));
        const QFontMetrics preview_metrics(meta_font(option));
        result.reply_author = name_metrics.elidedText(reply.sliced(2, split - 2), Qt::ElideRight, inner_max - 10);
        result.reply = preview_metrics.elidedText(reply.sliced(split + 1).left(kPreviewScanLength).simplified(), Qt::ElideRight, inner_max - 10);
        result.reply_height = name_metrics.height() + preview_metrics.height() + 6;
    }
    auto const origin = index.data(message_model::kForwardedFromRole).toString();
    if (!origin.isEmpty() || index.data(message_model::kMentionAllRole).toBool())
    {
        auto const font = date_font(option);
        QFontMetrics metrics(font);
        const auto label = origin.isEmpty() ? QStringLiteral("@所有人") : QStringLiteral("转发自 %1").arg(origin);
        result.forward_header = metrics.elidedText(label, Qt::ElideRight, inner_max - 10);
        result.forward_height = metrics.height() + 6;
    }
    result.sender = index.data(message_model::kSenderNameRole).toString();
    result.time = time_text(index);
    const bool deleted = index.data(message_model::kDeletedRole).toBool();
    if (!channel && !deleted && index.data(message_model::kEditedAtRole).toLongLong() > 0)
    {
        result.time = QStringLiteral("已编辑 ") + result.time;
    }
    result.delivery = static_cast<message_model::send_state>(index.data(message_model::kSendStateRole).toInt());
    result.read = index.data(message_model::kReadRole).toBool();
    result.day_start = starts_day(index);
    result.group_start = !channel && starts_group(index);
    result.group_end = !channel && ends_group(index);
    result.show_avatar = result.group_end && !deleted;
    if (result.group_start && index.data(message_model::kShowSenderRole).toBool())
    {
        const QFontMetrics name_metrics(sender_font(option));
        result.sender_label = name_metrics.elidedText(result.sender, Qt::ElideRight, inner_max);
        result.sender_height = name_metrics.height() + chat_theme::metrics().message.name_gap;
    }

    if (!channel)
    {
        result.top_margin = result.group_start ? chat_theme::metrics().message.margin_top : chat_theme::metrics().message.margin_top_attached;
    }

    auto const time_metrics = QFontMetrics(time_font(option));
    result.time_width = channel || result.time.isEmpty() ? 0 : time_metrics.horizontalAdvance(result.time);
    result.receipt_width = !deleted && (result.outgoing || result.delivery != message_model::kSent) ? 17 : 0;
    result.time_height = result.time_width || result.receipt_width ? time_metrics.height() : 0;
    auto const metadata_width = result.time_width + ((result.time_width > 0 && result.receipt_width > 0) ? 3 : 0) + result.receipt_width;

    result.bundle = index.data(message_model::kContentRole).toString() == QStringLiteral("bundle");
    message_text_source source;
    source.text = result.text;
    source.body = index.data(message_model::kTextRole).toString();
    source.card = result.bundle || result.poll.has_value();
    source.markdown = !source.card && index.data(message_model::kMarkdownRole).toBool();
    source.links = index.data(message_model::kContentRole).toString() == QStringLiteral("message") &&
                   !index.data(message_model::kDeletedRole).toBool() && index.data(message_model::kSendStateRole).toInt() == message_model::kSent &&
                   index.data(message_model::kAttachmentNameRole).toString().isEmpty();
    source.mentions = index.data(message_model::kMentionsRole).value<QList<mention_data>>();
    result.shaped = shape_message_text(source, option.font, inner_max);
    result.text_width = result.shaped->width;
    result.text_height = result.shaped->height;
    result.prefix_height = result.shaped->prefix_height;
    if (result.bundle || result.poll)
    {
        result.text_width = std::min(result.poll ? 350 : 320, inner_max);
        result.text_height = result.poll ? layout_poll_card(nullptr, option.font, result.text_width, result.text, *result.poll)
                                         : layout_bundle_card(nullptr, option.font, result.text_width, result.text);
    }
    auto content_width = std::max(result.text_width, result.file_width);
    if (result.file_width)
    {
        result.text_height = chat_theme::metrics().list.file_row_height;
    }
    auto content_height = result.text_height;
    auto const image_status = index.data(message_model::kImageStatusRole);
    if (image_status.isValid() && index.data(message_model::kAttachmentTypeRole).toString().startsWith(QStringLiteral("image/")))
    {
        result.image = index.data(message_model::kImageRole).value<QPixmap>();
        result.image_status = image_status.toString();
        result.image_width = channel ? inner_max : std::min(320, inner_max);
        result.image_height = 248;
        content_width = std::max(content_width, result.image_width);
        content_height += result.image_height;
    }
    if (metadata_width > 0)
    {
        int last_right = inner_max;
        int last_bottom = result.text_height;
        if (result.markdown())
        {
            const auto block = result.markdown()->lastBlock();
            if (block.isValid() && QTextCursor(block).currentFrame() == result.markdown()->rootFrame() &&
                !block.blockFormat().intProperty(QTextFormat::BlockQuoteLevel) && block.layout()->lineCount() > 0)
            {
                const auto line = block.layout()->lineAt(block.layout()->lineCount() - 1);
                const auto rect = result.markdown()->documentLayout()->blockBoundingRect(block);
                last_right = qCeil(rect.x() + line.naturalTextRect().right());
                last_bottom = result.prefix_height + qCeil(rect.y() + line.y() + line.height());
            }
        }
        else if (!result.file_width && !result.bundle && !result.poll && result.plain().lineCount() > 0)
        {
            const auto line = result.plain().lineAt(result.plain().lineCount() - 1);
            last_right = qCeil(line.naturalTextRect().right());
        }
        const auto inline_width = last_right + chat_theme::metrics().message.time_gap + metadata_width;
        if (inline_width <= inner_max)
        {
            content_width = std::max(content_width, inline_width);
            result.metadata_top = std::max(0, last_bottom - result.time_height);
        }
        else
        {
            content_width = std::max(content_width, metadata_width);
            result.metadata_top = result.text_height + 2;
        }
        content_height = std::max(content_height, result.image_height + result.metadata_top + result.time_height);
    }

    result.reactions = index.data(message_model::kReactionsRole).value<QList<reaction_data>>();
    int chip_x = 0;
    int chip_y = 6;
    auto const chip_height = time_metrics.height() + 8;
    for (auto const& reaction : result.reactions)
    {
        auto const width = time_metrics.horizontalAdvance(reaction.emoji + QStringLiteral(" %1").arg(reaction.users.size())) + 16;
        if (chip_x > 0 && chip_x + width > inner_max)
        {
            chip_x = 0;
            chip_y += chip_height + 4;
        }
        result.reaction_rects.push_back(QRect(chip_x, chip_y, width, chip_height));
        content_width = std::max(content_width, chip_x + width);
        chip_x += width + 4;
        result.reactions_height = chip_y + chip_height;
    }
    if (result.forward_height)
    {
        auto const font = date_font(option);
        content_width = std::max(content_width, 10 + QFontMetrics(font).horizontalAdvance(result.forward_header));
        content_height += result.forward_height;
    }
    if (result.reply_height)
    {
        content_width = std::max(content_width,
                                 10 + std::max(QFontMetrics(sender_font(option)).horizontalAdvance(result.reply_author),
                                               QFontMetrics(meta_font(option)).horizontalAdvance(result.reply)));
        content_height += result.reply_height;
    }
    if (result.sender_height)
    {
        content_width = std::max(content_width, QFontMetrics(sender_font(option)).horizontalAdvance(result.sender_label));
        content_height += result.sender_height;
    }
    content_height += result.reactions_height;

    result.bubble_width = channel ? bubble_max : std::min(bubble_max, content_width + result.padding_x * 2);
    result.bubble_height = content_height + result.padding_y * 2;
    if (result.show_avatar)
    {
        result.bubble_height = std::max(result.bubble_height, chat_theme::metrics().message.avatar);
    }
    result.unread_height = index.data(message_model::kUnreadBoundaryRole).toBool() ? chat_theme::metrics().message.date_height : 0;
    if (result.day_start && !date_text(index).isEmpty())
    {
        result.day_height = chat_theme::metrics().message.date_margin_top + chat_theme::metrics().message.date_height +
                            chat_theme::metrics().message.date_margin_bottom;
    }
    return result;
}

QPainterPath rounded_path(QRectF const& rect, qreal top_left, qreal top_right, qreal bottom_right, qreal bottom_left)
{
    QPainterPath path;
    path.moveTo(rect.left() + top_left, rect.top());
    path.lineTo(rect.right() - top_right, rect.top());
    path.quadTo(rect.right(), rect.top(), rect.right(), rect.top() + top_right);
    path.lineTo(rect.right(), rect.bottom() - bottom_right);
    path.quadTo(rect.right(), rect.bottom(), rect.right() - bottom_right, rect.bottom());
    path.lineTo(rect.left() + bottom_left, rect.bottom());
    path.quadTo(rect.left(), rect.bottom(), rect.left(), rect.bottom() - bottom_left);
    path.lineTo(rect.left(), rect.top() + top_left);
    path.quadTo(rect.left(), rect.top(), rect.left() + top_left, rect.top());
    path.closeSubpath();
    return path;
}

void paint_receipt(QPainter& painter, QRect const& rect, message_model::send_state state, bool read)
{
    const auto center = rect.center();
    auto pen = QPen(themed(state == message_model::kFailed ? "danger" : read ? "read" : "message_muted"));
    pen.setWidthF(1.4);
    pen.setCapStyle(Qt::RoundCap);
    pen.setJoinStyle(Qt::RoundJoin);
    painter.setPen(pen);
    painter.setBrush(Qt::NoBrush);

    if (state != message_model::kSent)
    {
        painter.drawEllipse(center, 5, 5);
        if (state == message_model::kFailed)
        {
            painter.drawLine(center + QPoint(0, -2), center + QPoint(0, 1));
            painter.drawPoint(center + QPoint(0, 3));
        }
        else
        {
            painter.drawLine(center + QPoint(0, -3), center);
            painter.drawLine(center, center + QPoint(2, 1));
        }
        return;
    }

    auto draw_check = [&](int x)
    {
        QPainterPath path;
        path.moveTo(x, rect.center().y());
        path.lineTo(x + 3, rect.center().y() + 3);
        path.lineTo(x + 8, rect.center().y() - 3);
        painter.drawPath(path);
    };

    if (read)
    {
        draw_check(rect.left());
        draw_check(rect.left() + 5);
    }
    else
    {
        draw_check(rect.left() + 5);
    }
}

QPainterPath bubble_path(QRect const& bubble, bool outgoing, bool group_start, bool group_end)
{
    auto const large = static_cast<qreal>(chat_theme::metrics().message.radius);
    auto const small = static_cast<qreal>(chat_theme::metrics().message.attached_radius);
    auto top_left = large;
    auto top_right = large;
    auto bottom_right = large;
    auto bottom_left = large;

    if (outgoing)
    {
        top_right = group_start ? large : small;
        bottom_right = group_end ? large : small;
    }
    else
    {
        top_left = group_start ? large : small;
        bottom_left = group_end ? large : small;
    }

    auto path = rounded_path(QRectF(bubble), top_left, top_right, bottom_right, bottom_left);
    if (!group_end)
    {
        return path;
    }

    QPainterPath tail;
    auto const bottom = static_cast<qreal>(bubble.bottom()) + 0.5;
    if (outgoing)
    {
        auto const right = static_cast<qreal>(bubble.right()) + 0.5;
        tail.moveTo(right - 4.0, bottom - chat_theme::metrics().message.tail_height);
        tail.cubicTo(right - 1.5, bottom - 4.5, right + 0.5, bottom - 1.5, right + chat_theme::metrics().message.tail_width, bottom);
        tail.cubicTo(right + 1.5, bottom + 0.3, right - 1.0, bottom - 0.3, right - 4.0, bottom - 2.0);
    }
    else
    {
        auto const left = static_cast<qreal>(bubble.left()) - 0.5;
        tail.moveTo(left + 4.0, bottom - chat_theme::metrics().message.tail_height);
        tail.cubicTo(left + 1.5, bottom - 4.5, left - 0.5, bottom - 1.5, left - chat_theme::metrics().message.tail_width, bottom);
        tail.cubicTo(left - 1.5, bottom + 0.3, left + 1.0, bottom - 0.3, left + 4.0, bottom - 2.0);
    }
    tail.closeSubpath();
    return path.united(tail);
}

}

message_delegate::message_delegate(QObject* parent, qint64 const* context_anchor, avatar_cache const* avatars)
    : QStyledItemDelegate(parent), context_anchor_(context_anchor), avatars_(avatars)
{
}

void message_delegate::clear_text_selection()
{
    text_index_ = QModelIndex{};
    anchor_ = cursor_ = 0;
    dragging_text_ = false;
}

bool message_delegate::select_text(message_list_view& view, QMouseEvent& event)
{
    const auto kind = event.type();
    const bool motion = kind == QEvent::MouseMove;
    if (kind == QEvent::MouseButtonRelease)
    {
        return event.button() == Qt::LeftButton && std::exchange(dragging_text_, false);
    }
    if (motion ? !(event.buttons() & Qt::LeftButton) : event.button() != Qt::LeftButton)
    {
        return false;
    }
    const auto point = event.position().toPoint();
    const auto index = motion ? QModelIndex(text_index_) : view.indexAt(point);
    if (!motion)
    {
        clear_text_selection();
        view.viewport()->update();
        press_point_ = point;
    }
    if (index.data(message_model::kContentRole).toString() != QStringLiteral("message") ||
        !index.data(message_model::kAttachmentNameRole).toString().isEmpty() ||
        (motion && !dragging_text_ && (point - press_point_).manhattanLength() < QApplication::startDragDistance()))
    {
        return false;
    }
    const auto option = view.item_option(index);
    const auto layout = calculate_layout(option, index);
    const int hit = layout.character_at(point - layout.text_origin(option.rect), motion);
    if (hit < 0)
    {
        return dragging_text_;
    }
    cursor_ = hit;
    if (!motion)
    {
        text_index_ = index;
        anchor_ = hit;
    }
    if (kind == QEvent::MouseButtonDblClick)
    {
        QTextDocument plain;
        if (!layout.markdown())
        {
            plain.setPlainText(layout.text);
        }
        QTextCursor word(layout.markdown() ? static_cast<QTextDocument*>(layout.markdown()) : &plain);
        word.setPosition(hit);
        word.select(QTextCursor::WordUnderCursor);
        anchor_ = word.selectionStart();
        cursor_ = word.selectionEnd();
    }
    dragging_text_ = motion || kind == QEvent::MouseButtonDblClick;
    if (dragging_text_)
    {
        view.setFocus(Qt::MouseFocusReason);
        view.viewport()->update(option.rect);
    }
    return dragging_text_;
}

QString message_delegate::selected_text(QModelIndex const& index, message_list_view const& view) const
{
    if (!index.isValid() || index != text_index_ || anchor_ == cursor_ || index.data(message_model::kDeletedRole).toBool())
    {
        return {};
    }
    const int start = std::min(anchor_, cursor_);
    const int length = std::abs(cursor_ - anchor_);
    if (!index.data(message_model::kMarkdownRole).toBool())
    {
        auto const role =
            index.data(message_model::kAttachmentNameRole).toString().isEmpty() ? message_model::kTextRole : message_model::kCaptionRole;
        return index.data(role).toString().mid(start, length);
    }
    const auto option = view.item_option(index);
    const auto layout = calculate_layout(option, index);
    QTextCursor text(layout.markdown());
    text.setPosition(start);
    text.setPosition(start + length, QTextCursor::KeepAnchor);
    return text.selectedText().replace(QChar::ParagraphSeparator, u'\n');
}

void message_delegate::paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    painter->save();
    painter->setRenderHint(QPainter::Antialiasing);

    auto const layout = calculate_layout(option, index);
    auto y = option.rect.top();
    auto const* timeline = qobject_cast<message_list_view const*>(option.widget);

    if (layout.band_height)
    {
        painter->fillRect(option.rect, themed("surface"));
        QRect band(option.rect.left(), y + layout.day_height + layout.unread_height, option.rect.width(), layout.band_height);
        painter->fillRect(band, themed("canvas"));
        painter->setFont(date_font(option));
        painter->setPen(themed("text_secondary"));
        painter->drawText(band, Qt::AlignCenter, layout.time);
    }
    if (layout.day_height > 0)
    {
        auto const label = date_text(index);
        auto const font = date_font(option);
        auto const metrics = QFontMetrics(font);
        auto const width = metrics.horizontalAdvance(label) + 20;
        QRect pill(option.rect.center().x() - width / 2,
                   y + chat_theme::metrics().message.date_margin_top,
                   width,
                   chat_theme::metrics().message.date_height);
        painter->setPen(Qt::NoPen);
        painter->setBrush(themed("day_pill"));
        painter->drawRoundedRect(pill, chat_theme::metrics().message.date_height / 2.0, chat_theme::metrics().message.date_height / 2.0);
        painter->setFont(font);
        painter->setPen(themed("text_secondary"));
        painter->drawText(pill, Qt::AlignCenter, label);
    }

    if (layout.unread_height)
    {
        QRect band(option.rect.left(), y + layout.day_height, option.rect.width(), layout.unread_height);
        auto const label = QStringLiteral("未读消息");
        painter->fillRect(band, themed("day_pill"));
        painter->setFont(date_font(option));
        painter->setPen(themed("text_secondary"));
        painter->drawText(band, Qt::AlignCenter, label);
    }
    auto const bubble = layout.bubble_rect(option.rect);
    auto const selectable = index.flags().testFlag(Qt::ItemIsSelectable);
    auto const selected = option.state.testFlag(QStyle::State_Selected);
    auto const area = option.rect.adjusted(0, layout.separator_height(), 0, 0);
    if (layout.band_height)
    {
        painter->fillRect(area, channel_tint(index.row()));
    }
    if (option.state.testFlag(QStyle::State_MouseOver) && !(layout.gutter && selected))
    {
        auto hover = themed("text");
        hover.setAlphaF(static_cast<float>(themed_opacity("message_hover")));
        painter->fillRect(area, hover);
    }
    if (layout.gutter && selectable)
    {
        if (selected)
        {
            painter->fillRect(area, themed("selected"));
        }
        QPoint center(option.rect.left() + chat_theme::metrics().message.side_margin + 9, std::min(bubble.center().y(), bubble.top() + 21));
        painter->setPen(QPen(themed(selected ? "accent" : "border_strong"), 1.5));
        painter->setBrush(selected ? QBrush(themed("accent")) : Qt::NoBrush);
        painter->drawEllipse(center, 9, 9);
        if (selected)
        {
            painter->setPen(QPen(themed("on_accent"), 2, Qt::SolidLine, Qt::RoundCap));
            painter->drawLine(center + QPoint(-4, 0), center + QPoint(-1, 3));
            painter->drawLine(center + QPoint(-1, 3), center + QPoint(5, -4));
        }
    }
    if (auto rect = layout.avatar_rect(option.rect); !rect.isEmpty())
    {
        paint_avatar(*painter, rect, layout.sender, 13, index.data(Qt::DecorationRole).value<QPixmap>());
    }

    QPainterPath path;
    if (layout.band_height)
    {
        path.addRect(bubble.adjusted(1, 1, -1, -1));
    }
    else
    {
        painter->setPen(Qt::NoPen);
        painter->setBrush(layout.outgoing ? themed("bubble_out") : themed("bubble_in"));
        path = bubble_path(bubble, layout.outgoing, layout.group_start, layout.group_end);
        painter->drawPath(path);
    }

    auto content_top = bubble.top() + layout.padding_y;
    auto const content_left = bubble.left() + layout.padding_x;
    auto const content_right = bubble.right() - layout.padding_x + 1;

    if (layout.sender_height)
    {
        painter->setFont(sender_font(option));
        painter->setPen(themed("message_sender"));
        painter->drawText(
            QRect(content_left, content_top, content_right - content_left, layout.sender_height - chat_theme::metrics().message.name_gap),
            Qt::AlignLeft | Qt::AlignVCenter,
            layout.sender_label);
        content_top += layout.sender_height;
    }
    if (layout.forward_height)
    {
        auto const font = date_font(option);
        painter->setFont(font);
        painter->setPen(themed("link"));
        painter->drawText(QRect(content_left + 9, content_top, content_right - content_left - 9, layout.forward_height - 5),
                          Qt::AlignLeft | Qt::AlignVCenter,
                          layout.forward_header);
        painter->fillRect(QRect(content_left, content_top + 1, 3, layout.forward_height - 7), themed("link"));
        content_top += layout.forward_height;
    }
    painter->setFont(option.font);
    if (layout.reply_height)
    {
        const auto rect = layout.reply_rect(option.rect).adjusted(0, 0, 0, -4);
        painter->fillRect(rect.adjusted(0, 1, 3 - rect.width(), -1), themed("link"));
        painter->setFont(sender_font(option));
        painter->setPen(themed("link"));
        painter->drawText(rect.adjusted(9, 0, 0, 0), Qt::AlignTop | Qt::AlignLeft, layout.reply_author);
        painter->setFont(meta_font(option));
        painter->setPen(themed("text_secondary"));
        painter->drawText(rect.adjusted(9, 0, 0, 0), Qt::AlignBottom | Qt::AlignLeft, layout.reply);
        content_top += layout.reply_height;
    }
    if (layout.image_height > 0)
    {
        QRect frame(content_left, content_top, layout.image_width, layout.image_height - 8);
        painter->setPen(Qt::NoPen);
        painter->setBrush(themed("subtle"));
        painter->drawRoundedRect(frame, 8, 8);
        if (!layout.image.isNull())
        {
            auto const size = layout.image.size().scaled(frame.size(), Qt::KeepAspectRatio);
            QRect target(QPoint(0, 0), size);
            target.moveCenter(frame.center());
            painter->setRenderHint(QPainter::SmoothPixmapTransform);
            painter->drawPixmap(target, layout.image);
        }
        else
        {
            painter->setPen(themed("text_secondary"));
            painter->drawText(frame.adjusted(12, 8, -12, -8), Qt::AlignCenter | Qt::TextWordWrap, layout.image_status);
        }
        if (!layout.chip.isEmpty())
        {
            painter->setFont(date_font(option));
            auto const rect = layout.chip_rect(option.rect, painter->fontMetrics());
            painter->setPen(Qt::NoPen);
            painter->setBrush(themed("media_overlay", "media_overlay"));
            painter->drawRoundedRect(rect, rect.height() / 2.0, rect.height() / 2.0);
            painter->setPen(themed("media_overlay_text"));
            painter->drawText(rect, Qt::AlignCenter, layout.chip);
        }
        content_top += layout.image_height;
    }
    painter->setPen(themed("text"));
    auto const metadata_width = layout.time_width + ((layout.time_width > 0 && layout.receipt_width > 0) ? 3 : 0) + layout.receipt_width;
    auto origin = layout.text_origin(option.rect);
    const int start = std::min(anchor_, cursor_);
    const int length = index == text_index_ ? std::abs(cursor_ - anchor_) : 0;
    QTextCharFormat highlight;
    highlight.setBackground(themed("accent"));
    highlight.setForeground(themed("on_accent"));
    QList<QTextLayout::FormatRange> selection;
    if (length && !layout.markdown())
    {
        selection.push_back({start, length, highlight});
    }
    if (layout.voice)
    {
        paint_voice_row(*painter,
                        QRect(origin, QSize(layout.file_width, chat_theme::metrics().list.file_row_height)),
                        option.font,
                        *layout.voice,
                        layout.playback,
                        layout.delivery == message_model::kSent);
    }
    else if (layout.file_width)
    {
        paint_file_row(*painter,
                       QRect(origin, QSize(layout.file_width, chat_theme::metrics().list.file_row_height)),
                       option.font,
                       layout.filename,
                       layout.file_details,
                       layout.transfer);
    }
    else
    {
        layout.plain().draw(painter, origin, selection);
    }
    if (layout.bundle || layout.poll)
    {
        painter->save();
        painter->translate(origin);
        if (layout.poll)
        {
            layout_poll_card(painter,
                             option.font,
                             layout.text_width,
                             layout.text,
                             *layout.poll,
                             nullptr,
                             nullptr,
                             index.data(message_model::kPollPendingRole).toBool(),
                             index.data(message_model::kPollDraftRole).toLongLong(),
                             nullptr,
                             avatars_);
        }
        else
        {
            layout_bundle_card(painter, option.font, layout.text_width, layout.text);
        }
        painter->restore();
    }
    else if (layout.markdown())
    {
        painter->save();
        painter->translate(origin + QPoint(0, layout.prefix_height));
        QAbstractTextDocumentLayout::PaintContext context;
        context.palette.setColor(QPalette::Text, themed("text"));
        context.palette.setColor(QPalette::Link, themed("link"));
        if (length && start + length < layout.markdown()->characterCount())
        {
            QTextCursor text(layout.markdown());
            text.setPosition(start);
            text.setPosition(start + length, QTextCursor::KeepAnchor);
            context.selections.push_back({text, highlight});
        }
        layout.markdown()->documentLayout()->draw(painter, context);
        layout.markdown()->draw_quote_guides(*painter);
        if (timeline)
        {
            timeline->code_copies_.paint(*painter, *layout.markdown(), index);
        }
        painter->restore();
    }

    if (metadata_width > 0)
    {
        auto const metadata_y = content_top + layout.metadata_top;
        auto metadata_x = content_right - metadata_width;
        if (layout.time_width > 0)
        {
            auto const font = time_font(option);
            painter->setFont(font);
            painter->setPen(themed("message_muted"));
            QRect time_rect(metadata_x, metadata_y, layout.time_width, layout.time_height);
            painter->drawText(time_rect, Qt::AlignRight | Qt::AlignVCenter, layout.time);
            metadata_x += layout.time_width;
            if (layout.receipt_width > 0)
            {
                metadata_x += 3;
            }
        }
        if (layout.receipt_width > 0)
        {
            QRect receipt_rect(metadata_x, metadata_y, layout.receipt_width, layout.time_height);
            paint_receipt(*painter, receipt_rect, layout.delivery, layout.read);
        }
    }

    auto const own_reaction = index.data(message_model::kOwnReactionRole).toString();
    painter->setFont(time_font(option));
    for (int i = 0; i < layout.reactions.size(); ++i)
    {
        auto const& reaction = layout.reactions[i];
        auto const rect = layout.reaction_rect(option.rect, i);
        auto const mine = reaction.emoji == own_reaction;
        painter->setPen(Qt::NoPen);
        painter->setBrush(themed(mine ? "reaction_own" : "selected"));
        painter->drawRoundedRect(rect, 10, 10);
        painter->setPen(themed("reaction_text"));
        painter->drawText(rect, Qt::AlignCenter, reaction.emoji + QStringLiteral(" %1").arg(reaction.users.size()));
    }

    const bool located =
        (context_anchor_ && index.data(message_model::kIdRole).toLongLong() == *context_anchor_) || (timeline && timeline->is_location(index));
    const bool focused = (option.state & QStyle::State_HasFocus) && (option.state & QStyle::State_KeyboardFocusChange);
    if (!layout.gutter && (located || focused))
    {
        painter->setPen(QPen(themed("message_focus"), 1.5));
        painter->setBrush(Qt::NoBrush);
        painter->setClipRect(option.rect, Qt::IntersectClip);
        painter->drawPath(path);
    }

    painter->restore();
}

QSize message_delegate::sizeHint(QStyleOptionViewItem const& option, QModelIndex const& index) const
{
    auto const layout = calculate_layout(option, index);
    return {
        option.rect.width(),
        layout.separator_height() + layout.top_margin + layout.bubble_height + chat_theme::metrics().message.margin_bottom,
    };
}

bool message_delegate::on_separator(QStyleOptionViewItem const& option, QModelIndex const& index, QPoint position)
{
    auto const layout = calculate_layout(option, index);
    auto const y = position.y() - option.rect.top();
    return y >= 0 && y < layout.separator_height();
}

QUrl message_delegate::link_at(QStyleOptionViewItem const& option, QModelIndex const& index, QPoint position)
{
    return calculate_layout(option, index).link_at(option.rect, position, index);
}

message_code message_delegate::code_at(QStyleOptionViewItem const& option, QModelIndex const& index, QPoint point)
{
    if (!index.data(message_model::kMarkdownRole).toBool())
    {
        return {};
    }
    auto layout = calculate_layout(option, index);
    return layout.markdown()->code_at(point - layout.text_origin(option.rect) - QPoint(0, layout.prefix_height));
}

bool message_delegate::helpEvent(QHelpEvent* event, QAbstractItemView* view, QStyleOptionViewItem const& option, QModelIndex const& index)
{
    if (event->type() == QEvent::ToolTip && view->selectionMode() != QAbstractItemView::ExtendedSelection)
    {
        auto const layout = calculate_layout(option, index);
        for (int i = 0; i < layout.reactions.size(); ++i)
        {
            if (layout.reaction_rect(option.rect, i).contains(event->pos()))
            {
                auto names = index.data(message_model::kReactionNamesRole).toStringList().value(i);
                QToolTip::showText(event->globalPos(),
                                   QStringLiteral("<p>%1</p>").arg(names.toHtmlEscaped()),
                                   view->viewport(),
                                   layout.reaction_rect(option.rect, i));
                return true;
            }
        }
        if (layout.poll)
        {
            auto pt = event->pos() - layout.text_origin(option.rect);
            QString tip;
            layout_poll_card(nullptr, option.font, layout.text_width, layout.text, *layout.poll, &pt, nullptr, false, 0, &tip);
            if (!tip.isEmpty())
            {
                QToolTip::showText(event->globalPos(), tip, view);
                return true;
            }
        }
        if (layout.delivery == message_model::kFailed && layout.bubble_rect(option.rect).contains(event->pos()))
        {
            const auto error = index.data(message_model::kSendErrorRole).toString();
            QToolTip::showText(event->globalPos(), error.isEmpty() ? QStringLiteral("发送失败") : error.toHtmlEscaped(), view);
            return true;
        }
        if (layout.avatar_rect(option.rect).contains(event->pos()))
        {
            QToolTip::showText(event->globalPos(), layout.sender.toHtmlEscaped(), view);
            return true;
        }
        if (layout.markdown())
        {
            auto const point = event->pos() - layout.text_origin(option.rect) - QPoint(0, layout.prefix_height);
            if (auto command = task_command(layout.markdown()->documentLayout()->anchorAt(point)); !command.isEmpty())
            {
                QToolTip::showText(event->globalPos(), QStringLiteral("回复 %1").arg(command), view);
                return true;
            }
        }
        auto url = layout.link_at(option.rect, event->pos(), index);
        if (!url.isEmpty())
        {
            QToolTip::showText(event->globalPos(), url.toString(QUrl::FullyEncoded).toHtmlEscaped(), view);
            return true;
        }
    }
    return QStyledItemDelegate::helpEvent(event, view, option, index);
}

bool message_delegate::editorEvent(QEvent* event, QAbstractItemModel* model, QStyleOptionViewItem const& option, QModelIndex const& index)
{
    (void)model;
    if (event->type() != QEvent::MouseButtonRelease)
    {
        return false;
    }

    auto const* mouse = static_cast<QMouseEvent*>(event);
    auto const* view = qobject_cast<QAbstractItemView const*>(option.widget);
    if (view && view->selectionMode() == QAbstractItemView::ExtendedSelection)
    {
        return false;
    }
    if (mouse->button() != Qt::LeftButton)
    {
        return false;
    }

    auto const layout = calculate_layout(option, index);
    if (auto id = index.data(message_model::kReplyTargetRole).toLongLong(); id && layout.reply_rect(option.rect).contains(mouse->pos()))
    {
        emit reply_clicked(id);
        return true;
    }
    if (layout.poll)
    {
        int action = 0;
        auto point = mouse->position().toPoint() - layout.text_origin(option.rect);
        layout_poll_card(nullptr,
                         option.font,
                         layout.text_width,
                         layout.text,
                         *layout.poll,
                         &point,
                         &action,
                         index.data(message_model::kPollPendingRole).toBool(),
                         index.data(message_model::kPollDraftRole).toLongLong());
        if (context_anchor_)
        {
            return false;
        }
        if (action == kPollSolution)
        {
            QToolTip::showText(mouse->globalPosition().toPoint(),
                               QString::fromStdString(layout.poll->explanation).toHtmlEscaped(),
                               option.widget ? const_cast<QWidget*>(option.widget) : nullptr);
            return true;
        }
        if (action > 0 || action == kPollSubmit)
        {
            emit vote_clicked(index, action);
        }
        else if (action < 0)
        {
            emit content_clicked(index);
        }
        if (action)
        {
            return true;
        }
    }
    if (auto kind = index.data(message_model::kContentRole).toString();
        kind == QStringLiteral("bundle") &&
        QRect(layout.text_origin(option.rect), QSize(layout.text_width, layout.text_height)).contains(mouse->position().toPoint()))
    {
        emit content_clicked(index);
        return true;
    }
    if (layout.markdown())
    {
        auto const point = mouse->position() - layout.text_origin(option.rect) - QPoint(0, layout.prefix_height);
        auto const anchor = layout.markdown()->documentLayout()->anchorAt(point);
        if (auto command = task_command(anchor); !command.isEmpty())
        {
            if (!context_anchor_ && layout.delivery == message_model::kSent)
            {
                emit task_clicked(index, command);
            }
            return true;
        }
        auto const code = layout.markdown()->code_for_link(QUrl(anchor));
        if (code.frame >= 0)
        {
            emit copy_code_requested(index, code);
            return true;
        }
    }
    if (auto url = layout.link_at(option.rect, mouse->position().toPoint(), index); !url.isEmpty())
    {
        QDesktopServices::openUrl(url);
        return true;
    }
    auto const origin = layout.text_origin(option.rect);
    if (!layout.chip.isEmpty() && layout.chip_rect(option.rect, QFontMetrics(date_font(option))).contains(mouse->pos()))
    {
        emit attachment_clicked(index, false);
        return true;
    }
    if (layout.image_height > 0 &&
        QRect(origin - QPoint(0, layout.image_height), QSize(layout.image_width, layout.image_height - 8)).contains(mouse->pos()))
    {
        emit attachment_clicked(index, layout.delivery == message_model::kSent);
        return true;
    }
    if (layout.voice && layout.delivery == message_model::kSent &&
        QRect(origin, QSize(layout.file_width, chat_theme::metrics().list.file_row_height)).contains(mouse->pos()))
    {
        emit voice_clicked(index);
        return true;
    }
    if (layout.file_width && QRect(origin, QSize(layout.file_width, chat_theme::metrics().list.file_row_height)).contains(mouse->pos()))
    {
        emit attachment_clicked(index, false);
        return true;
    }
    for (int i = 0; i < layout.reactions.size(); ++i)
    {
        auto const rect = layout.reaction_rect(option.rect, i);
        if (rect.contains(mouse->position().toPoint()))
        {
            emit reaction_clicked(index, layout.reactions[i].emoji);
            return true;
        }
    }
    if (!layout.avatar_rect(option.rect).contains(mouse->position().toPoint()))
    {
        return false;
    }

    emit avatar_clicked(index);
    return true;
}
