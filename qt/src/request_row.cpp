#include "request_row.hpp"

#include <algorithm>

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

request_row::request_row(pending_request request, QList<request_choice> const& choices, QWidget* parent)
    : QFrame(parent), request_(std::move(request)), choices_(choices)
{
    setObjectName(QStringLiteral("requestRow"));
    setProperty("requestRow", true);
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
    name_->setObjectName(QStringLiteral("requestName"));
    text->addWidget(name_);
    detail_ = new QLabel(this);
    detail_->setObjectName(QStringLiteral("requestDetail"));
    text->addWidget(detail_);
    layout->addLayout(text, 1);
    outcome_ = new QLabel(this);
    outcome_->setObjectName(QStringLiteral("requestOutcome"));
    outcome_->hide();
    layout->addWidget(outcome_);
    for (auto const& choice : choices_)
    {
        auto* button = make_button(choice.text, choice.name, choice.primary);
        connect(button, &QPushButton::clicked, this, [this, id = choice.id] { emit chosen(id); });
        actions_.push_back(button);
        layout->addWidget(button);
    }
    set_request(request_);
}

QPushButton* request_row::make_button(QString const& text, QString const& name, bool primary)
{
    auto* button = new QPushButton(text, this);
    button->setObjectName(name);
    button->setAccessibleName(text);
    button->setAutoDefault(false);
    button->setProperty("primary", primary);
    button->setProperty("requestButton", true);
    button->setFixedHeight(30);
    button->setCursor(Qt::PointingHandCursor);
    return button;
}

void request_row::set_request(pending_request request)
{
    request_ = std::move(request);
    name_->setText(request_.user.display_name());
    setAccessibleName(request_.user.display_name());
    update_detail();
    set_avatar(image_);
}

void request_row::set_note(QString note)
{
    note_ = std::move(note);
    setAccessibleDescription(note_);
    update_detail();
}

void request_row::set_follow_up(int after, QString const& text, QString const& name)
{
    follow_up_after_ = after;
    if (!follow_up_)
    {
        follow_up_ = make_button(text, name, true);
        follow_up_->hide();
        connect(follow_up_, &QPushButton::clicked, this, &request_row::follow_up_requested);
        layout()->addWidget(follow_up_);
    }
    follow_up_->setText(text);
    follow_up_->setObjectName(name);
}

void request_row::update_detail()
{
    QStringList parts{QStringLiteral("@") + request_.user.username};
    if (auto const when = elapsed_text(request_.created_at); !when.isEmpty())
    {
        parts.push_back(when);
    }
    if (!resolved_ && !note_.isEmpty())
    {
        parts.push_back(note_);
    }
    detail_->setText(parts.join(QStringLiteral(" · ")));
}

void request_row::set_avatar(QPixmap const& image)
{
    image_ = image;
    avatar_->setPixmap(
        avatar_icon(request_.user.display_name(), kAvatarSize, image_, static_cast<quint64>(request_.user.id)).pixmap(kAvatarSize, kAvatarSize));
}

void request_row::set_busy(bool busy)
{
    busy_ = busy;
    update_buttons();
}

void request_row::set_available(bool available)
{
    available_ = available;
    update_buttons();
}

void request_row::resolve(int choice)
{
    resolved_ = true;
    busy_ = false;
    for (auto* button : actions_)
    {
        button->hide();
    }
    auto const found = std::ranges::find(choices_, choice, &request_choice::id);
    outcome_->setText(found != choices_.end() ? found->outcome : QString{});
    outcome_->show();
    if (follow_up_)
    {
        follow_up_->setVisible(choice == follow_up_after_);
    }
    update_detail();
    update_buttons();
}

void request_row::update_buttons()
{
    for (auto* button : actions_)
    {
        button->setEnabled(available_ && !busy_);
    }
    if (follow_up_)
    {
        follow_up_->setEnabled(available_);
    }
}

void request_row::mouseReleaseEvent(QMouseEvent* event)
{
    QFrame::mouseReleaseEvent(event);
    if (event->button() == Qt::LeftButton && rect().contains(event->position().toPoint()))
    {
        emit details_requested();
    }
}
