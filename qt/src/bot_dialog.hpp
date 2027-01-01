#ifndef CHAT_QT_SRC_BOT_DIALOG_HPP
#define CHAT_QT_SRC_BOT_DIALOG_HPP

#include <QtGlobal>
#include <utility>

class client_bridge;
class QWidget;

std::pair<qint64, qint64> show_bot_dialog(QWidget* parent, client_bridge& client);

#endif
