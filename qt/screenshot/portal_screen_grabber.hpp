#ifndef CHAT_QT_SCREENSHOT_PORTAL_SCREEN_GRABBER_HPP
#define CHAT_QT_SCREENSHOT_PORTAL_SCREEN_GRABBER_HPP

#include "screen_grabber.hpp"

#include <QVariantMap>

class portal_screen_grabber final : public screen_grabber
{
    Q_OBJECT

   public:
    ~portal_screen_grabber() override;
    void grab() override;

   private slots:
    void response(uint code, QVariantMap values);

   private:
    void fail();

    QString request_path_;
};

#endif
