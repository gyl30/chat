#ifndef CHAT_QT_SRC_PUBLISH_DIALOG_HPP
#define CHAT_QT_SRC_PUBLISH_DIALOG_HPP

#include <QtGlobal>

class client_bridge;
class QWidget;

void show_publish_dialog(QWidget* parent, client_bridge& client, qint64 conversation);

#endif
