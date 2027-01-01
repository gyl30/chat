#ifndef CHAT_QT_SRC_MESSAGE_THREAD_HPP
#define CHAT_QT_SRC_MESSAGE_THREAD_HPP

#include <QtGlobal>

class chat_widget;
class client_bridge;

qint64 show_message_thread(chat_widget& chat, client_bridge& client, qint64 room, qint64 anchor);

#endif
