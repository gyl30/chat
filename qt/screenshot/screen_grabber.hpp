#ifndef CHAT_QT_SCREENSHOT_SCREEN_GRABBER_HPP
#define CHAT_QT_SCREENSHOT_SCREEN_GRABBER_HPP

#include <memory>
#include <QImage>
#include <QList>
#include <QObject>
#include <QPointer>
#include <QScreen>

struct screen_shot
{
    QPointer<QScreen> screen;
    QImage image;
};

class screen_grabber : public QObject
{
    Q_OBJECT

   public:
    using QObject::QObject;
    virtual void grab() = 0;

   signals:
    void grabbed(QList<screen_shot> shots);
    void failed();
    void canceled();
};

std::unique_ptr<screen_grabber> make_screen_grabber();
QList<screen_shot> split_desktop_image(QImage const& desktop);

#endif
