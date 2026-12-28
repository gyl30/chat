#include "screen_grabber.hpp"

#include <QGuiApplication>
#include <QPixmap>

#if defined(CHAT_HAVE_DBUS)
#include "portal_screen_grabber.hpp"
#endif

namespace
{

class qt_screen_grabber final : public screen_grabber
{
   public:
    void grab() override
    {
        QList<screen_shot> shots;
        for (auto* screen : QGuiApplication::screens())
        {
            auto image = screen->grabWindow(0).toImage();
            if (image.isNull() || screen->geometry().isEmpty())
            {
                emit failed();
                return;
            }
            image.setDevicePixelRatio(qreal(image.width()) / screen->geometry().width());
            shots.push_back({screen, std::move(image)});
        }
        if (shots.isEmpty())
        {
            emit failed();
            return;
        }
        emit grabbed(std::move(shots));
    }
};

#if defined(CHAT_HAVE_DBUS)
bool wayland_session()
{
    return QGuiApplication::platformName().startsWith(QStringLiteral("wayland")) ||
           qEnvironmentVariable("XDG_SESSION_TYPE") == QStringLiteral("wayland");
}
#endif

}

std::unique_ptr<screen_grabber> make_screen_grabber()
{
#if defined(CHAT_HAVE_DBUS)
    if (wayland_session())
    {
        return std::make_unique<portal_screen_grabber>();
    }
#endif
    return std::make_unique<qt_screen_grabber>();
}

QList<screen_shot> split_desktop_image(QImage const& desktop)
{
    QRect area;
    for (auto* screen : QGuiApplication::screens())
    {
        area |= screen->geometry();
    }
    if (desktop.isNull() || area.isEmpty())
    {
        return {};
    }
    auto const ratio = qreal(desktop.width()) / area.width();
    QList<screen_shot> shots;
    for (auto* screen : QGuiApplication::screens())
    {
        auto const geometry = screen->geometry().translated(-area.topLeft());
        auto const source =
            QRectF(geometry.x() * ratio, geometry.y() * ratio, geometry.width() * ratio, geometry.height() * ratio).toAlignedRect() & desktop.rect();
        if (source.isEmpty())
        {
            continue;
        }
        auto image = desktop.copy(source);
        image.setDevicePixelRatio(qreal(image.width()) / geometry.width());
        shots.push_back({screen, std::move(image)});
    }
    return shots;
}
