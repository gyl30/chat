#include "portal_screen_grabber.hpp"

#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusObjectPath>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QFile>
#include <QUrl>
#include <QUuid>

namespace
{
QString const kPortal = QStringLiteral("org.freedesktop.portal.Desktop");
QString const kRequestInterface = QStringLiteral("org.freedesktop.portal.Request");
}

portal_screen_grabber::~portal_screen_grabber()
{
    if (!request_path_.isEmpty())
    {
        QDBusConnection::sessionBus().asyncCall(QDBusMessage::createMethodCall(kPortal, request_path_, kRequestInterface, "Close"));
    }
}

void portal_screen_grabber::grab()
{
    auto bus = QDBusConnection::sessionBus();
    auto const token = QStringLiteral("chat") + QUuid::createUuid().toString(QUuid::Id128);
    auto const sender = bus.baseService().mid(1).replace('.', '_');
    request_path_ = "/org/freedesktop/portal/desktop/request/" + sender + '/' + token;
    if (!bus.connect(kPortal, request_path_, kRequestInterface, "Response", this, SLOT(response(uint, QVariantMap))))
    {
        fail();
        return;
    }
    auto call = QDBusMessage::createMethodCall(kPortal, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Screenshot", "Screenshot");
    call << QString{} << QVariantMap{{"handle_token", token}, {"interactive", false}};
    auto* watcher = new QDBusPendingCallWatcher(bus.asyncCall(call), this);
    connect(watcher,
            &QDBusPendingCallWatcher::finished,
            this,
            [this, watcher]
            {
                QDBusPendingReply<QDBusObjectPath> reply = *watcher;
                watcher->deleteLater();
                if (reply.isError())
                {
                    fail();
                }
            });
}

void portal_screen_grabber::response(uint code, QVariantMap values)
{
    request_path_.clear();
    if (code == 1)
    {
        emit canceled();
        return;
    }
    auto const uri = QUrl(values.value("uri").toString());
    if (code != 0 || !uri.isLocalFile())
    {
        fail();
        return;
    }
    QImage desktop(uri.toLocalFile());
    QFile::remove(uri.toLocalFile());
    auto shots = split_desktop_image(desktop);
    if (shots.isEmpty())
    {
        fail();
        return;
    }
    emit grabbed(std::move(shots));
}

void portal_screen_grabber::fail()
{
    request_path_.clear();
    emit failed();
}
