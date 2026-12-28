#ifndef CHAT_QT_SRC_VOICE_PRESENTATION_HPP
#define CHAT_QT_SRC_VOICE_PRESENTATION_HPP

#include <optional>

#include <QMetaType>
#include <QString>

#include <chat/voice.hpp>

#include "message_data.hpp"

class QFont;
class QPainter;
class QRect;

struct voice_playback
{
    enum class phase
    {
        kIdle,
        kLoading,
        kPlaying,
        kPaused,
    };
    phase state = phase::kIdle;
    qint64 position_ms = 0;
};
Q_DECLARE_METATYPE(voice_playback)

QString voice_duration_text(qint64 duration_ms);
QString voice_clock_text(qint64 elapsed_ms);
QString voice_label(qint64 duration_ms);
std::optional<voice_data> to_voice_data(std::optional<chat::voice_info> const& value);
std::optional<chat::voice_info> to_voice_info(std::optional<voice_data> const& value);
int voice_row_width(qint64 duration_ms, int available);
void paint_voice_row(QPainter& painter, QRect const& rect, QFont font, voice_data const& voice, voice_playback const& playback, bool interactive);

#endif
