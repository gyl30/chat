#include "friend_request_row.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QMouseEvent>
#include <QPushButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "presence.hpp"

namespace
{
constexpr int kAvatarSize = 40;
}

friend_request_row::friend_request_row(friend_request_data request, direction way, QWidget* parent)
    : QFrame(parent), request_(std::move(request)), way_(way)
{
    setObjectName(QStringLiteral("friendRequestRow"));
    setCursor(Qt::PointingHandCursor);
    setAttribute(Qt::WA_Hover);
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(16, 8, 16, 8);
    layout->setSpacing(12);
    avatar_ = new QLabel(this);
    avatar_->setFixedSize(kAvatarSize, kAvatarSize);
    layout->addWidget(avatar_);
    auto* text = new QVBoxLayout;
    text->setContentsMargins(0, 0, 0, 0);
    text->setSpacing(2);
    name_ = new QLabel(this);
    name_->setObjectName(QStringLiteral("friendRequestName"));
    text->addWidget(name_);
    detail_ = new QLabel(this);
    detail_->setObjectName(QStringLiteral("friendRequestDetail"));
    text->addWidget(detail_);
    layout->addLayout(text, 1);
    outcome_ = new QLabel(this);
    outcome_->setObjectName(QStringLiteral("friendRequestOutcome"));
    outcome_->hide();
    layout->addWidget(outcome_);
    if (way_ == direction::kIncoming)
    {
        actions_ = {make_button(QStringLiteral("拒绝"), QStringLiteral("friendRequestRejectButton"), false),
                    make_button(QStringLiteral("接受"), QStringLiteral("friendRequestAcceptButton"), true)};
        connect(actions_[0], &QPushButton::clicked, this, [this] { emit action_requested(friend_action::kReject); });
        connect(actions_[1], &QPushButton::clicked, this, [this] { emit action_requested(friend_action::kAccept); });
    }
    else
    {
        actions_ = {make_button(QStringLiteral("撤回"), QStringLiteral("friendRequestCancelButton"), false)};
        connect(actions_[0], &QPushButton::clicked, this, [this] { emit action_requested(friend_action::kCancel); });
    }
    for (auto* button : actions_)
    {
        layout->addWidget(button);
    }
    chat_ = make_button(QStringLiteral("发消息"), QStringLiteral("friendRequestChatButton"), true);
    chat_->hide();
    connect(chat_, &QPushButton::clicked, this, &friend_request_row::chat_requested);
    layout->addWidget(chat_);
    set_request(request_);
}

QPushButton* friend_request_row::make_button(QString const& text, QString const& name, bool primary)
{
    auto* button = new QPushButton(text, this);
    button->setObjectName(name);
    button->setAccessibleName(text);
    button->setAutoDefault(false);
    button->setProperty("primary", primary);
    button->setFixedHeight(30);
    button->setCursor(Qt::PointingHandCursor);
    return button;
}

void friend_request_row::set_request(friend_request_data request)
{
    request_ = std::move(request);
    auto const name = request_.user.display_name();
    name_->setText(name);
    QStringList parts{QStringLiteral("@") + request_.user.username};
    if (auto const when = elapsed_text(request_.created_at); !when.isEmpty())
    {
        parts.push_back(when);
    }
    if (way_ == direction::kOutgoing && !resolved_)
    {
        parts.push_back(QStringLiteral("等待对方确认"));
    }
    detail_->setText(parts.join(QStringLiteral(" · ")));
    setAccessibleName(name);
    setAccessibleDescription(way_ == direction::kIncoming ? QStringLiteral("请求添加你为好友") : QStringLiteral("等待对方确认"));
    set_avatar(image_);
}

void friend_request_row::set_avatar(QPixmap const& image)
{
    image_ = image;
    avatar_->setPixmap(
        avatar_icon(request_.user.display_name(), kAvatarSize, image_, static_cast<quint64>(request_.user.id)).pixmap(kAvatarSize, kAvatarSize));
}

void friend_request_row::set_busy(bool busy)
{
    busy_ = busy;
    update_buttons();
}

void friend_request_row::set_available(bool available)
{
    available_ = available;
    update_buttons();
}

void friend_request_row::resolve(friend_action action)
{
    resolved_ = true;
    busy_ = false;
    for (auto* button : actions_)
    {
        button->hide();
    }
    outcome_->setText(action == friend_action::kAccept   ? QStringLiteral("已添加")
                      : action == friend_action::kReject ? QStringLiteral("已拒绝")
                                                         : QStringLiteral("已撤回"));
    outcome_->show();
    chat_->setVisible(action == friend_action::kAccept);
    set_request(request_);
    update_buttons();
}

void friend_request_row::update_buttons()
{
    for (auto* button : actions_)
    {
        button->setEnabled(available_ && !busy_);
    }
    chat_->setEnabled(available_);
}

void friend_request_row::mouseReleaseEvent(QMouseEvent* event)
{
    QFrame::mouseReleaseEvent(event);
    if (event->button() == Qt::LeftButton && rect().contains(event->position().toPoint()))
    {
        emit details_requested();
    }
}
