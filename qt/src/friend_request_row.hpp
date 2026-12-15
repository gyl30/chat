#ifndef CHAT_QT_SRC_FRIEND_REQUEST_ROW_HPP
#define CHAT_QT_SRC_FRIEND_REQUEST_ROW_HPP

#include "friend_action.hpp"
#include "pending_request.hpp"

class QWidget;
class request_row;

request_row* make_friend_request_row(pending_request request, bool incoming, QWidget* parent);

#endif
