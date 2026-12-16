#include "friend_action.hpp"

#include "theme.hpp"

bool confirm_contact_removal(QWidget* parent, QString const& name)
{
    return confirm_action(parent,
                          QStringLiteral("删除好友"),
                          QStringLiteral("删除与 %1 的好友关系？双方将无法继续发送新消息，聊天记录和群成员资格会保留。").arg(name),
                          QStringLiteral("删除好友"));
}
