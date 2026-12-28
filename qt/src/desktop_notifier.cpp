#include "desktop_notifier.hpp"

#include <utility>

#include <QCoreApplication>
#include <QGuiApplication>
#include <QSystemTrayIcon>
#if defined(CHAT_HAVE_DBUS)
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QDBusServiceWatcher>
#include <QDebug>
#endif

#if defined(CHAT_HAVE_DBUS)
namespace
{
auto const notification_service = QStringLiteral("org.freedesktop.Notifications");
auto const notification_path = QStringLiteral("/org/freedesktop/Notifications");
auto const pending_name = QStringLiteral("desktopNotificationPending");

QString current_owner(QDBusConnection const& bus)
{
    return bus.interface() ? bus.interface()->serviceOwner(notification_service).value() : QString();
}

void close_notification(QString const& owner, uint id)
{
    auto message = QDBusMessage::createMethodCall(owner, notification_path, notification_service, QStringLiteral("CloseNotification"));
    message << id;
    QDBusConnection::sessionBus().asyncCall(message);
}
}
#endif

desktop_notifier::desktop_notifier(QSystemTrayIcon& fallback, std::function<bool()> deliverable, QObject* parent)
    : QObject(parent), fallback_(fallback), deliverable_(std::move(deliverable))
{
#if defined(CHAT_HAVE_DBUS)
    auto bus = QDBusConnection::sessionBus();
    bus.connect(notification_service,
                notification_path,
                notification_service,
                QStringLiteral("ActionInvoked"),
                this,
                SLOT(action_invoked(uint, QString, QDBusMessage)));
    bus.connect(notification_service,
                notification_path,
                notification_service,
                QStringLiteral("NotificationClosed"),
                this,
                SLOT(closed(uint, uint, QDBusMessage)));
    bus.connect(notification_service,
                notification_path,
                notification_service,
                QStringLiteral("ActivationToken"),
                this,
                SLOT(activation_token(uint, QString, QDBusMessage)));
    auto* watcher = new QDBusServiceWatcher(notification_service, bus, QDBusServiceWatcher::WatchForOwnerChange, this);
    connect(watcher,
            &QDBusServiceWatcher::serviceOwnerChanged,
            this,
            [this](QString const&, QString const& old_owner, QString const&)
            {
                if (owner_ == old_owner)
                {
                    tokens_.clear();
                    owner_.clear();
                }
                for (auto* pending : findChildren<QDBusPendingCallWatcher*>(pending_name, Qt::FindDirectChildrenOnly))
                {
                    if (pending->property("notificationOwner").toString() == old_owner)
                    {
                        pending->setProperty("cancelled", true);
                    }
                }
            });
#endif
}

void desktop_notifier::show(QString const& title, QString const& summary)
{
#if defined(CHAT_HAVE_DBUS)
    auto bus = QDBusConnection::sessionBus();
    auto const owner = current_owner(bus);
    if (!owner.isEmpty())
    {
        auto message = QDBusMessage::createMethodCall(owner, notification_path, notification_service, QStringLiteral("Notify"));
        QVariantMap hints{{QStringLiteral("urgency"), QVariant::fromValue(uchar(1))}};
        if (!QGuiApplication::desktopFileName().isEmpty())
        {
            hints.insert(QStringLiteral("desktop-entry"), QGuiApplication::desktopFileName());
        }
        message << QCoreApplication::applicationName() << uint(0) << QStringLiteral("dialog-information") << title << summary
                << QStringList{QStringLiteral("default"), QStringLiteral("显示 Chat")} << hints << 10000;
        auto* pending = new QDBusPendingCallWatcher(bus.asyncCall(message), this);
        pending->setObjectName(pending_name);
        pending->setProperty("notificationOwner", owner);
        connect(pending,
                &QDBusPendingCallWatcher::finished,
                this,
                [this, pending, owner]
                {
                    QDBusPendingReply<uint> reply = *pending;
                    pending->deleteLater();
                    if (reply.isError())
                    {
                        qWarning() << "Desktop notification delivery failed:" << reply.error().name();
                        return;
                    }
                    auto const id = reply.value();
                    if (current_owner(QDBusConnection::sessionBus()) != owner || pending->property("cancelled").toBool() || !deliverable_())
                    {
                        close_notification(owner, id);
                        return;
                    }
                    if (owner_ != owner)
                    {
                        tokens_.clear();
                    }
                    owner_ = owner;
                    tokens_.insert(id, {});
                });
        return;
    }
#endif
    if (QSystemTrayIcon::isSystemTrayAvailable() && QSystemTrayIcon::supportsMessages())
    {
        fallback_.showMessage(title, summary, QSystemTrayIcon::Information);
    }
}

void desktop_notifier::clear()
{
#if defined(CHAT_HAVE_DBUS)
    auto const owner = std::exchange(owner_, {});
    auto const notifications = std::exchange(tokens_, {});
    for (auto id : notifications.keys())
    {
        close_notification(owner, id);
    }
    for (auto* pending : findChildren<QDBusPendingCallWatcher*>(pending_name, Qt::FindDirectChildrenOnly))
    {
        pending->setProperty("cancelled", true);
    }
#endif
}

#if defined(CHAT_HAVE_DBUS)
void desktop_notifier::activation_token(uint id, QString const& token, QDBusMessage const& message)
{
    auto it = tokens_.find(id);
    if (message.service() == owner_ && it != tokens_.end())
    {
        it.value() = token;
    }
}

void desktop_notifier::action_invoked(uint id, QString const& action, QDBusMessage const& message)
{
    if (message.service() == owner_ && tokens_.contains(id) && action == QStringLiteral("default") && deliverable_())
    {
        emit activated(std::exchange(tokens_[id], {}));
    }
}

void desktop_notifier::closed(uint id, uint reason, QDBusMessage const& message)
{
    (void)reason;
    if (message.service() == owner_)
    {
        tokens_.remove(id);
    }
}
#endif
