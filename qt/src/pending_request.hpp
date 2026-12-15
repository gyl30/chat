#ifndef CHAT_QT_SRC_PENDING_REQUEST_HPP
#define CHAT_QT_SRC_PENDING_REQUEST_HPP

#include <QList>
#include <QMetaType>
#include <QtGlobal>

#include "user_data.hpp"

struct pending_request
{
    user_data user;
    qint64 created_at = 0;
};

Q_DECLARE_METATYPE(QList<pending_request>)

#endif
