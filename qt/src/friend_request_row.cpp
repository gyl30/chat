#include "friend_request_row.hpp"

#include "request_row.hpp"

request_row* make_friend_request_row(pending_request request, bool incoming, QWidget* parent)
{
    auto const id = [](friend_action action) { return static_cast<int>(action); };
    QList<request_choice> choices;
    if (incoming)
    {
        choices = {{id(friend_action::kReject), QStringLiteral("拒绝"), QStringLiteral("friendRequestRejectButton"), QStringLiteral("已拒绝")},
                   {id(friend_action::kAccept), QStringLiteral("接受"), QStringLiteral("friendRequestAcceptButton"), QStringLiteral("已添加"), true}};
    }
    else
    {
        choices = {{id(friend_action::kCancel), QStringLiteral("撤回"), QStringLiteral("friendRequestCancelButton"), QStringLiteral("已撤回")}};
    }
    auto* row = new request_row(std::move(request), choices, parent);
    row->set_note(incoming ? QString{} : QStringLiteral("等待对方确认"));
    row->set_follow_up(id(friend_action::kAccept), QStringLiteral("发消息"), QStringLiteral("friendRequestChatButton"));
    return row;
}
