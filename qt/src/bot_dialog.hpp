#ifndef CHAT_QT_SRC_BOT_DIALOG_HPP
#define CHAT_QT_SRC_BOT_DIALOG_HPP

#include <QtGlobal>

class client_bridge;
class QWidget;

void show_bot_dialog(QWidget* parent, client_bridge& client);

#endif
