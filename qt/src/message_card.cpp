#include "message_card.hpp"
#include "avatar.hpp"

#include <chat/message.hpp>
#include "theme_manager.hpp"
#include "theme.hpp"
#include <QPainter>
#include <QTextLayout>

namespace
{
QFont title_font(QFont font)
{
    font.setWeight(static_cast<QFont::Weight>(chat_theme::metrics().weight.semibold));
    return font;
}

int card_footer(QPainter* painter, QFont const& font, int y, int width, QString const& state, QString const& action)
{
    int const height = QFontMetrics(font).height();
    if (painter)
    {
        painter->setPen(themed("border"));
        painter->drawLine(0, y, width - 1, y);
        QRect row(0, y + 6, width, height);
        painter->setFont(font);
        painter->setPen(themed("text_secondary"));
        painter->drawText(row, Qt::AlignLeft | Qt::AlignVCenter, state);
        painter->setPen(themed("link"));
        painter->drawText(row, Qt::AlignRight | Qt::AlignVCenter, action);
    }
    return y + height + 10;
}
}

int layout_bundle_card(QPainter* painter, QFont const& font, int width, QString const& summary)
{
    auto const lines = QStringView(summary).split(u'\n');
    QFontMetrics const metrics(font);
    auto const title = title_font(font);
    int y = QFontMetrics(title).height() + 6;
    if (painter)
    {
        painter->setPen(themed("text"));
        painter->setFont(title);
        painter->drawText(QRect(0, 0, width, y), Qt::AlignTop, QStringLiteral("聊天记录"));
        painter->setFont(font);
        painter->setPen(themed("text_secondary"));
    }
    for (qsizetype i = 1; i + 1 < lines.size() && i <= 3; ++i)
    {
        if (painter)
        {
            auto line = lines[i].toString();
            if (i == 3 && lines.size() > 5)
            {
                line += QChar(0x2026);
            }
            painter->drawText(QRect(0, y, width, metrics.height()), Qt::AlignLeft, metrics.elidedText(line, Qt::ElideRight, width));
        }
        y += metrics.height() + 2;
    }
    return card_footer(painter, font, y + 5, width, lines.size() > 1 ? lines.last().toString() : QString{}, QStringLiteral("查看记录 ›"));
}

bool has_poll_results(chat::poll_summary const& p) { return !p.anonymous && p.participants && (p.closed || p.selection); }

QList<int> poll_percentages(chat::poll_summary const& p)
{
    QList<int> result(p.options.size(), 0);
    if (!p.participants)
    {
        return result;
    }
    QList<int> order;
    int left = 100;
    auto remainder = [&](int i) { return p.options[i].votes * 100 % p.participants; };
    for (int i = 0; i < result.size(); ++i)
    {
        result[i] = int(100 * p.options[i].votes / p.participants);
        left -= result[i];
        order.append(i);
    }
    if (left <= 0 || left > result.size())
    {
        return result;
    }
    std::ranges::sort(order,
                      [&](int a, int b)
                      {
                          if (remainder(a) != remainder(b))
                          {
                              return remainder(a) > remainder(b);
                          }
                          return result[a] < result[b];
                      });
    for (int i = 0; i < order.size() && left > 0;)
    {
        int j = i + 1;
        auto first = order[i];
        if (!remainder(first))
        {
            break;
        }
        while (j < order.size() && remainder(order[j]) == remainder(first) && result[order[j]] == result[first])
        {
            ++j;
        }
        if (j - i <= left)
        {
            left -= j - i;
            for (int k = i; k < j; ++k)
            {
                ++result[order[k]];
            }
        }
        i = j;
    }
    return result;
}
int layout_poll_card(QPainter* painter,
                     QFont const& font,
                     int width,
                     QString const& question,
                     chat::poll_summary const& poll,
                     QPoint const* point,
                     int* action,
                     bool pending,
                     qint64 draft,
                     QString* tooltip,
                     avatar_cache const* avatars)
{
    auto const title = title_font(font);
    QFontMetrics const metrics(font);
    auto const small = chat_font(font, chat_theme::metrics().font.meta);
    QFontMetrics const small_metrics(small);
    auto text_row = [&](int y, int x, int available, QFont const& face, QString text, QColor ink)
    {
        QTextLayout paragraph(text.replace(u'\n', QChar::LineSeparator), face);
        QTextOption wrap;
        wrap.setWrapMode(QTextOption::WrapAtWordBoundaryOrAnywhere);
        paragraph.setTextOption(wrap);
        int height = 0;
        paragraph.beginLayout();
        for (auto line = paragraph.createLine(); line.isValid(); line = paragraph.createLine())
        {
            line.setLineWidth(available);
            line.setPosition({0., qreal(height)});
            height += qCeil(line.height());
        }
        paragraph.endLayout();
        if (painter)
        {
            painter->setPen(ink);
            paragraph.draw(painter, {qreal(x), qreal(y)});
        }
        return height;
    };
    int y = text_row(0, 0, width, title, question, themed("text")) + 4;
    const bool results = poll.selection || poll.closed;
    QString type = poll.closed ? QStringLiteral("最终结果")
                   : poll.quiz ? (poll.anonymous ? QStringLiteral("匿名测验") : QStringLiteral("测验"))
                               : (poll.anonymous ? QStringLiteral("匿名投票") : QStringLiteral("投票"));
    const int solution_width = poll.explanation.empty() ? 0 : 26;
    const int avatar_width = int(poll.recent.size()) * 15 + 5;
    const int type_height = text_row(y, 0, width - avatar_width - solution_width, small, type, themed("text_secondary"));
    if (painter)
    {
        int x = std::min(width - avatar_width - solution_width, small_metrics.horizontalAdvance(type) + 8);
        for (const auto& person : poll.recent)
        {
            paint_avatar(*painter,
                         {x, y, 18, 18},
                         QString::fromStdString(person.nickname.empty() ? person.username : person.nickname),
                         10,
                         avatars ? avatars->image(person.id) : QPixmap{});
            x += 15;
        }
    }
    if (solution_width)
    {
        QRect hit(width - solution_width, y - 2, solution_width, 24);
        if (painter)
        {
            painter->setBrush(Qt::NoBrush);
            painter->setPen(QPen(themed("link"), 1.5));
            painter->drawEllipse(hit.center(), 8, 8);
            painter->setFont(title);
            painter->drawText(hit, Qt::AlignCenter, QStringLiteral("?"));
        }
        if (point && hit.contains(*point))
        {
            if (action)
            {
                *action = kPollSolution;
            }
            if (tooltip)
            {
                *tooltip = QStringLiteral("查看答案解析");
            }
        }
    }
    y += std::max(18, type_height) + 8;
    const auto percents = poll_percentages(poll);
    auto percent_font = font;
    percent_font.setWeight(static_cast<QFont::Weight>(chat_theme::metrics().weight.semibold));
    const QFontMetrics percent_metrics(percent_font);
    const int result_left = percent_metrics.horizontalAdvance(QStringLiteral("100%")) + 12;
    auto const& sizes = chat_theme::metrics().poll;
    for (const auto& option : poll.options)
    {
        auto bit = chat::poll_bit(option.position);
        bool chosen = (poll.selection & bit) != 0;
        bool correct = poll.correct == option.position;
        int left = results ? result_left : sizes.answer_left;
        int h = text_row(y + 5, left, width - left, font, QString::fromStdString(option.label), themed("text"));
        QRect row(0, y, width, h + (results ? 18 : 20));
        auto ink = themed(correct ? "online" : poll.quiz && chosen ? "danger" : "accent");
        if (painter)
        {
            painter->setFont(font);
            if (results)
            {
                const auto percent = percents[option.position - 1];
                painter->setFont(percent_font);
                painter->setPen(themed("text_secondary"));
                painter->drawText(QRect(0, y + 5, left - 5, percent_metrics.height()), Qt::AlignRight, QString::number(percent) + u'%');
                const auto bar_y = y + 5 + std::max(h, percent_metrics.height()) + sizes.bar_gap;
                const auto available = width - left - sizes.bar_right;
                auto track = ink;
                track.setAlphaF(0.15f);
                painter->setPen(Qt::NoPen);
                painter->setBrush(track);
                painter->drawRoundedRect(QRectF(left, bar_y, available, sizes.bar_height), 2, 2);
                painter->setBrush(ink);
                const auto length = sizes.bar_min_width + (available - sizes.bar_min_width) * percent / 100.;
                painter->drawRoundedRect(QRectF(left, bar_y, length, sizes.bar_height), 2, 2);
                if (chosen || correct)
                {
                    QPoint p(left - 16, bar_y + sizes.bar_height / 2);
                    painter->setPen(Qt::NoPen);
                    painter->setBrush(ink);
                    painter->drawEllipse(p, 7, 7);
                    painter->setPen(QPen(themed("on_accent"), 1.6, Qt::SolidLine, Qt::RoundCap));
                    if (poll.quiz && !correct)
                    {
                        painter->drawLine(p - QPoint(3, 3), p + QPoint(3, 3));
                        painter->drawLine(p - QPoint(3, -3), p + QPoint(3, -3));
                    }
                    else
                    {
                        painter->drawLine(p - QPoint(4, 1), p + QPoint(-1, 2));
                        painter->drawLine(p + QPoint(-1, 2), p + QPoint(5, -4));
                    }
                }
            }
            else
            {
                QRectF box(1, y + 5 + (metrics.height() - sizes.radio) / 2. + 1, sizes.radio - 2, sizes.radio - 2);
                auto const center = box.center();
                auto const marked = (draft & bit) != 0;
                auto const shape = [&](QRectF const& area)
                {
                    if (poll.multiple)
                    {
                        painter->drawRoundedRect(area, 3, 3);
                    }
                    else
                    {
                        painter->drawEllipse(area);
                    }
                };
                painter->setBrush(Qt::NoBrush);
                if (pending && marked)
                {
                    painter->setPen(QPen(themed("accent"), 2, Qt::SolidLine, Qt::RoundCap));
                    painter->drawArc(box, 40 * 16, 260 * 16);
                }
                else if (marked)
                {
                    painter->setPen(QPen(themed("accent"), 2));
                    painter->setBrush(themed("accent"));
                    shape(box);
                    painter->setPen(QPen(themed("on_accent"), 1.8, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
                    painter->drawPolyline(QPolygonF{center + QPointF(-4, 0), center + QPointF(-1, 3), center + QPointF(4, -3)});
                }
                else
                {
                    auto ring = themed("text_secondary");
                    ring.setAlphaF(point && row.contains(*point) ? 1.f : 0.7f);
                    painter->setPen(QPen(ring, 2));
                    shape(box);
                }
            }
        }
        if (point && row.contains(*point))
        {
            if (results && tooltip)
            {
                *tooltip = QStringLiteral("%1 票").arg(option.votes);
            }
            if (!results && !pending && action)
            {
                *action = int(option.position);
            }
        }
        y += row.height();
    }
    auto footer = [&](QString label, int command, bool enabled)
    {
        QRect rect(0, y + 4, width, metrics.height() + 12);
        if (painter)
        {
            painter->setPen(themed(enabled ? "link" : "text_muted"));
            painter->setFont(title);
            painter->drawText(rect, Qt::AlignCenter, label);
        }
        if (enabled && action && point && rect.contains(*point))
        {
            *action = command;
        }
        y += rect.height() + 4;
    };
    if (has_poll_results(poll))
    {
        footer(QStringLiteral("查看结果（%1）").arg(poll.participants), kPollResults, true);
    }
    else if (poll.multiple && !results)
    {
        footer(QStringLiteral("投票"), kPollSubmit, draft && !pending);
    }
    else
    {
        auto count = !poll.participants ? (poll.quiz ? QStringLiteral("暂无作答") : QStringLiteral("暂无投票"))
                                        : (poll.quiz ? QStringLiteral("%1 人作答") : QStringLiteral("%1 人投票")).arg(poll.participants);
        if (poll.anonymous && !poll.multiple)
        {
            y += text_row(y + 3, 0, width, small, count, themed("text_secondary")) + 4;
        }
        else
        {
            QRect rect(0, y + 6, width, small_metrics.height());
            if (painter)
            {
                painter->setPen(themed("text_secondary"));
                painter->setFont(small);
                painter->drawText(rect, Qt::AlignCenter, count);
            }
            y += rect.height() + 16;
        }
    }
    return y;
}
