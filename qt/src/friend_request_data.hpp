#ifndef CHAT_QT_SRC_FRIEND_REQUEST_DATA_HPP
#define CHAT_QT_SRC_FRIEND_REQUEST_DATA_HPP

#include <QList>
#include <QMetaType>
#include <QtGlobal>

#include "user_data.hpp"

enum class friend_action
{
    kAdd,
    kAccept,
    kReject,
    kCancel,
};

struct friend_request_data
{
    user_data user;
    qint64 created_at = 0;
};

Q_DECLARE_METATYPE(QList<friend_request_data>)

#endif
