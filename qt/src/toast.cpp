#include "toast.hpp"

#include <algorithm>

#include <QEvent>
#include <QGraphicsOpacityEffect>
#include <QHBoxLayout>
#include <QPropertyAnimation>
#include <QStyle>
#include <QTimer>

#include "theme.hpp"

namespace
{
constexpr int kFadeInMs = 160;
constexpr int kFadeOutMs = 320;
constexpr int kInfoHoldMs = 2000;
constexpr int kErrorHoldMs = 4000;
constexpr int kHoldPerCharacterMs = 40;
constexpr int kMaxWidth = 420;
}

toast::toast(QWidget& host) : QFrame(&host), host_(host)
{
    setObjectName(QStringLiteral("toast"));
    setAttribute(Qt::WA_StyledBackground);
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(18, 10, 18, 10);
    label_ = new feedback_label(this);
    label_->setObjectName(QStringLiteral("toastText"));
    label_->setWordWrap(true);
    label_->setAlignment(Qt::AlignCenter);
    layout->addWidget(label_);
    opacity_ = new QGraphicsOpacityEffect(this);
    opacity_->setOpacity(0);
    setGraphicsEffect(opacity_);
    animation_ = new QPropertyAnimation(opacity_, "opacity", this);
    connect(animation_,
            &QPropertyAnimation::finished,
            this,
            [this]
            {
                if (opacity_->opacity() <= 0)
                {
                    hide();
                }
            });
    hold_ = new QTimer(this);
    hold_->setSingleShot(true);
    connect(hold_, &QTimer::timeout, this, [this] { fade(0); });
    host_.installEventFilter(this);
    hide();
}

void toast::show_message(QString message, toast_kind kind)
{
    if (message.isEmpty())
    {
        return;
    }
    show();
    raise();
    if (kind == toast_kind::kError)
    {
        label_->show_error(message);
    }
    else
    {
        label_->show_status(message);
    }
    setProperty("error", kind == toast_kind::kError);
    style()->unpolish(this);
    style()->polish(this);
    place();
    fade(1);
    auto const base = kind == toast_kind::kError ? kErrorHoldMs : kInfoHoldMs;
    hold_->start(base + static_cast<int>(message.size()) * kHoldPerCharacterMs);
}

QString toast::text() const { return label_->text(); }

void toast::place()
{
    label_->setMaximumWidth(std::min(kMaxWidth, host_.width() - 64));
    adjustSize();
    move((host_.width() - width()) / 2, (host_.height() - height()) / 2);
}

void toast::fade(qreal target)
{
    animation_->stop();
    animation_->setDuration(target > 0 ? kFadeInMs : kFadeOutMs);
    animation_->setStartValue(opacity_->opacity());
    animation_->setEndValue(target);
    animation_->start();
}

bool toast::eventFilter(QObject* watched, QEvent* event)
{
    if (watched == &host_ && event->type() == QEvent::Resize && isVisible())
    {
        place();
    }
    return QFrame::eventFilter(watched, event);
}

void toast::enterEvent(QEnterEvent* event)
{
    QFrame::enterEvent(event);
    if (hold_->isActive() || animation_->endValue().toReal() <= 0)
    {
        hold_->stop();
        fade(1);
    }
}

void toast::leaveEvent(QEvent* event)
{
    QFrame::leaveEvent(event);
    if (isVisible())
    {
        hold_->start(kInfoHoldMs);
    }
}
