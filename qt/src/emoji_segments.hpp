#ifndef CHAT_QT_SRC_EMOJI_SEGMENTS_HPP
#define CHAT_QT_SRC_EMOJI_SEGMENTS_HPP

#include <QList>
#include <QPair>
#include <QString>

QList<QPair<int, int>> emoji_segments(QString const& text);
QList<int> grapheme_ends(QString const& text);
QString grapheme_prefix(QString const& text, qsizetype limit);

#endif
