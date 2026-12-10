#include "reconnect_controller.hpp"

#include <algorithm>
#include <array>

#include <QTimer>

reconnect_controller::reconnect_controller(std::function<bool()> connected, QObject* parent)
    : QObject(parent),
      connected_(std::move(connected)),
      retry_timer_(new QTimer(this)),
      countdown_timer_(new QTimer(this)),
      notice_timer_(new QTimer(this)),
      recovered_timer_(new QTimer(this))
{
    retry_timer_->setSingleShot(true);
    countdown_timer_->setInterval(1000);
    notice_timer_->setSingleShot(true);
    recovered_timer_->setSingleShot(true);

    connect(retry_timer_, &QTimer::timeout, this, &reconnect_controller::retry_now);
    connect(countdown_timer_,
            &QTimer::timeout,
            this,
            [this]
            {
                if (seconds_left_ > 1)
                {
                    --seconds_left_;
                    announce_countdown();
                }
            });
    connect(notice_timer_,
            &QTimer::timeout,
            this,
            [this]
            {
                if (!active_)
                {
                    return;
                }
                notice_visible_ = true;
                if (retry_timer_->isActive())
                {
                    announce_countdown();
                }
                else
                {
                    emit status_changed(QStringLiteral("正在连接…"), false);
                }
            });
    connect(recovered_timer_,
            &QTimer::timeout,
            this,
            [this]
            {
                if (!active_ && connected_())
                {
                    emit status_changed({}, false);
                }
            });
}

void reconnect_controller::begin()
{
    if (active_)
    {
        return;
    }
    active_ = true;
    notice_visible_ = false;
    attempt_ = 0;
    seconds_left_ = 0;
    retry_timer_->stop();
    countdown_timer_->stop();
    recovered_timer_->stop();
    notice_timer_->start(1000);
}

void reconnect_controller::retry_now()
{
    if (!active_ || connected_())
    {
        return;
    }
    retry_timer_->stop();
    countdown_timer_->stop();
    seconds_left_ = 0;
    if (notice_visible_)
    {
        emit status_changed(QStringLiteral("正在连接…"), false);
    }
    emit attempt_requested();
}

void reconnect_controller::schedule()
{
    if (!active_ || retry_timer_->isActive())
    {
        return;
    }
    constexpr std::array kDelays = {1, 2, 4, 8, 15};
    auto const index = std::min(attempt_, static_cast<int>(kDelays.size()) - 1);
    seconds_left_ = kDelays[static_cast<std::size_t>(index)];
    ++attempt_;
    emit waiting();
    notice_timer_->stop();
    notice_visible_ = true;
    announce_countdown();
    countdown_timer_->start();
    retry_timer_->start(seconds_left_ * 1000);
}

void reconnect_controller::announce_countdown()
{
    if (active_ && notice_visible_)
    {
        emit status_changed(QStringLiteral("连接中断，%1 秒后重连 · 立即重试").arg(seconds_left_), true);
    }
}

void reconnect_controller::finish()
{
    retry_timer_->stop();
    countdown_timer_->stop();
    notice_timer_->stop();
    active_ = false;
    attempt_ = 0;
    seconds_left_ = 0;
    if (notice_visible_)
    {
        emit status_changed(QStringLiteral("已重新连接"), false);
        recovered_timer_->start(1200);
    }
    else
    {
        emit status_changed({}, false);
    }
    notice_visible_ = false;
}

void reconnect_controller::stop()
{
    retry_timer_->stop();
    countdown_timer_->stop();
    notice_timer_->stop();
    recovered_timer_->stop();
    active_ = false;
    notice_visible_ = false;
    attempt_ = 0;
    seconds_left_ = 0;
    emit status_changed({}, false);
}

bool reconnect_controller::scheduled() const { return retry_timer_->isActive(); }
