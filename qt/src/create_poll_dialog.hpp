#ifndef CHAT_QT_SRC_CREATE_POLL_DIALOG_HPP
#define CHAT_QT_SRC_CREATE_POLL_DIALOG_HPP

#include <QtGlobal>

class client_bridge;
class chat_widget;

void compose_poll(client_bridge& client, chat_widget& chat, qint64 room);

#endif
