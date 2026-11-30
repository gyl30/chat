#pragma once

#include <QList>
#include <QPair>
#include <QString>

QList<QPair<int, int>> emoji_segments(QString const& text);
QList<int> grapheme_ends(QString const& text);
QString grapheme_prefix(QString const& text, qsizetype limit);
