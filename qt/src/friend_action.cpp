#include "friend_action.hpp"

#include "theme.hpp"

bool confirm_contact_removal(QWidget* parent, QString const& name)
{
    return confirm_action(parent,
                          QStringLiteral("删除好友"),
                          QStringLiteral("删除与 %1 的好友关系？双方将无法继续发送新消息，聊天记录和群成员资格会保留。").arg(name),
                          QStringLiteral("删除好友"));
}

bool confirm_user_block(QWidget* parent, QString const& name)
{
    return confirm_action(
        parent,
        QStringLiteral("拉黑 %1").arg(name),
        QStringLiteral("拉黑后，对方无法给你发消息、加你为好友或拉你进群；你也不能给对方发消息。已有的好友关系和聊天记录会保留，可随时取消拉黑。"),
        QStringLiteral("拉黑"));
}
