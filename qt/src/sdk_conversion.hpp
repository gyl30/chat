#ifndef CHAT_QT_SRC_SDK_CONVERSION_HPP
#define CHAT_QT_SRC_SDK_CONVERSION_HPP

#include <functional>
#include <optional>
#include <string>
#include <vector>

#include <QList>
#include <QString>

#include <chat/conversation.hpp>
#include <chat/error.hpp>
#include <chat/friendship.hpp>
#include <chat/member.hpp>
#include <chat/message.hpp>
#include <chat/presence.hpp>
#include <chat/user.hpp>

#include "conversation_data.hpp"
#include "member_data.hpp"
#include "message_data.hpp"
#include "presence_data.hpp"
#include "user_data.hpp"

using remark_lookup = std::function<QString(qint64)>;

std::string to_utf8(QString const& value);
QString from_utf8(std::string const& value);
QString to_attachment_name(std::string const& value);
QString display_error(chat::error const& value);

QList<reaction_data> to_reactions(std::vector<chat::reaction> const& values);
read_positions to_read_positions(std::vector<chat::read_position> const& values);
user_data to_user_data(chat::user const& user);
user_data to_contact_data(chat::contact_entry const& item);
member_data to_member_data(chat::conversation_member const& user);
presence_data to_presence_data(chat::presence const& value);
quoted_message_data to_reply_data(std::optional<chat::quoted_message> const& reply, remark_lookup const& remarks);
message_data to_message_data(chat::message const& value, remark_lookup const& remarks);
QList<message_data> to_messages(std::vector<chat::message> const& values, remark_lookup const& remarks);
conversation_data to_conversation_data(chat::conversation const& item, remark_lookup const& remarks);

#endif
