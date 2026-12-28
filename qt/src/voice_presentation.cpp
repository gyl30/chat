#include "voice_presentation.hpp"

#include <algorithm>

#include <QPainter>

#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
QString clock(qint64 seconds) { return QStringLiteral("%1:%2").arg(seconds / 60).arg(seconds % 60, 2, 10, QLatin1Char('0')); }
}

QString voice_duration_text(qint64 duration_ms) { return clock(chat::voice_seconds(duration_ms)); }

QString voice_clock_text(qint64 elapsed_ms) { return clock(std::max<qint64>(0, elapsed_ms) / 1000); }

QString voice_label(qint64 duration_ms) { return QStringLiteral("[语音] ") + voice_duration_text(duration_ms); }

std::optional<voice_data> to_voice_data(std::optional<chat::voice_info> const& value)
{
    if (!value)
    {
        return std::nullopt;
    }
    return voice_data{value->duration_ms, QByteArray::fromHex(QByteArray::fromStdString(value->waveform))};
}

std::optional<chat::voice_info> to_voice_info(std::optional<voice_data> const& value)
{
    if (!value)
    {
        return std::nullopt;
    }
    return chat::voice_info{value->duration_ms, value->waveform.toHex().toStdString()};
}

int voice_row_width(qint64 duration_ms, int available)
{
    auto const seconds = std::min<qint64>(chat::voice_seconds(duration_ms), 60);
    return std::min(available, static_cast<int>(190 + seconds * 2));
}

void paint_voice_row(QPainter& painter, QRect const& rect, QFont font, voice_data const& voice, voice_playback const& playback, bool interactive)
{
    painter.save();
    painter.setRenderHint(QPainter::Antialiasing);
    auto const button = QRect(rect.left(), rect.top() + (rect.height() - 42) / 2, 42, 42);
    auto const accent = themed("accent");
    auto const foreground = themed("on_accent");
    painter.setPen(Qt::NoPen);
    painter.setBrush(interactive ? accent : themed("accent_disabled"));
    painter.drawEllipse(button);
    auto const center = button.center() + QPoint(1, 1);
    using enum voice_playback::phase;
    switch (playback.state)
    {
        case kPlaying:
            painter.setPen(QPen(foreground, 3, Qt::SolidLine, Qt::RoundCap));
            for (auto const x : {-4, 4})
            {
                painter.drawLine(center + QPoint(x, -6), center + QPoint(x, 6));
            }
            break;
        case kLoading:
            painter.setBrush(Qt::NoBrush);
            painter.setPen(QPen(foreground, 2, Qt::SolidLine, Qt::RoundCap));
            painter.drawArc(button.adjusted(10, 10, -10, -10), 90 * 16, 270 * 16);
            break;
        default:
            painter.setBrush(foreground);
            painter.drawPolygon(QPolygon{center + QPoint(-4, -8), center + QPoint(8, 0), center + QPoint(-4, 8)});
            break;
    }
    auto const area = rect.adjusted(button.width() + 10, 0, 0, 0);
    font = chat_font(font, chat_theme::metrics().font.meta);
    QFontMetrics const metrics(font);
    auto const label = playback.state == kIdle ? voice_duration_text(voice.duration_ms) : voice_clock_text(playback.position_ms);
    auto const label_width = metrics.horizontalAdvance(QStringLiteral("00:00"));
    auto const wave = QRect(area.left(), area.top() + area.height() / 2 - 12, std::max(0, area.width() - label_width - 8), 24);
    auto const samples = voice.waveform.isEmpty() ? QByteArray(1, '\0') : voice.waveform;
    auto const bars = std::max(1, std::min<int>(wave.width() / 4, 48));
    auto const played = playback.state == kIdle ? 0.0 : std::clamp(double(playback.position_ms) / std::max<qint64>(1, voice.duration_ms), 0.0, 1.0);
    auto muted = themed("text_secondary");
    muted.setAlphaF(0.55);
    painter.setPen(Qt::NoPen);
    for (int i = 0; i < bars; ++i)
    {
        auto const sample = static_cast<unsigned char>(samples[static_cast<qsizetype>(i) * samples.size() / bars]);
        auto const height = std::max(3, sample * wave.height() / 255);
        auto const x = wave.left() + i * wave.width() / bars;
        painter.setBrush((i + 0.5) / bars <= played ? accent : muted);
        painter.drawRoundedRect(QRectF(x, wave.center().y() - height / 2.0, 2.5, height), 1.25, 1.25);
    }
    painter.setFont(font);
    painter.setPen(themed("text_secondary"));
    painter.drawText(QRect(area.right() - label_width, area.top(), label_width, area.height()), Qt::AlignVCenter | Qt::AlignRight, label);
    painter.restore();
}
