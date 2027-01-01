#ifndef CHAT_QT_SRC_BOT_BINDINGS_DIALOG_HPP
#define CHAT_QT_SRC_BOT_BINDINGS_DIALOG_HPP

#include "client_bridge.hpp"

class QWidget;

void show_bot_bindings(QWidget* parent, client_bridge& client, chat::bot_info const& bot);

#endif
