#ifndef CHAT_QT_SRC_JOIN_GROUP_DIALOG_HPP
#define CHAT_QT_SRC_JOIN_GROUP_DIALOG_HPP

#include <optional>

#include <QString>

class QWidget;

std::optional<QString> ask_invite_token(QWidget* parent);

#endif
