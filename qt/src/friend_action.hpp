#ifndef CHAT_QT_SRC_FRIEND_ACTION_HPP
#define CHAT_QT_SRC_FRIEND_ACTION_HPP

#include <QString>

class QWidget;

enum class friend_action
{
    kAdd,
    kAccept,
    kReject,
};

bool confirm_contact_removal(QWidget* parent, QString const& name);
bool confirm_user_block(QWidget* parent, QString const& name);

#endif
