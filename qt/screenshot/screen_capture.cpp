#include "screen_capture.hpp"
#include "capture_session.hpp"
#include "screen_grabber.hpp"

screen_capture::screen_capture(QObject* parent) : QObject(parent) {}

screen_capture::~screen_capture() = default;

void screen_capture::start()
{
    if (grabber_ || session_)
    {
        return;
    }
    grabber_ = make_screen_grabber();
    connect(
        grabber_.get(),
        &screen_grabber::grabbed,
        this,
        [this](QList<screen_shot> shots)
        {
            grabber_.reset();
            session_ = std::make_unique<capture_session>(std::move(shots));
            connect(session_.get(), &capture_session::captured, this, &screen_capture::captured);
            connect(session_.get(), &capture_session::closed, this, &screen_capture::closed);
            session_->show();
        },
        Qt::QueuedConnection);
    connect(
        grabber_.get(),
        &screen_grabber::failed,
        this,
        [this]
        {
            grabber_.reset();
            emit failed();
            emit closed();
        },
        Qt::QueuedConnection);
    connect(
        grabber_.get(),
        &screen_grabber::canceled,
        this,
        [this]
        {
            grabber_.reset();
            emit closed();
        },
        Qt::QueuedConnection);
    grabber_->grab();
}
