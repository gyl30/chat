#ifndef CHAT_QT_SRC_PRESENCE_HPP
#define CHAT_QT_SRC_PRESENCE_HPP

#include <QString>

inline QString presence_text(bool online) { return online ? QStringLiteral("在线") : QString{}; }

#endif
