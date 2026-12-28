#pragma once

#include <QGuiApplication>
#include <QWindow>
#include <cstdint>

#if defined(Q_OS_LINUX) && QT_VERSION >= QT_VERSION_CHECK(6, 10, 0) && __has_include(<QtGui/qpa/qplatformwindow_p.h>)
#include <QtGui/qpa/qplatformwindow_p.h>
#if QT_CONFIG(wayland)
#define CHAT_QT_WAYLAND_HANDLES
#if __has_include(<QtWaylandClient/private/qwaylandwindow_p.h>)
#include <QtWaylandClient/private/qwaylandwindow_p.h>
#define CHAT_QT_WAYLAND_ACTIVATION
#endif

inline QNativeInterface::Private::QWaylandWindow *chat_wayland_window()
{
    for (auto *window : QGuiApplication::topLevelWindows()) {
        if (window->objectName() == QStringLiteral("chatMainWindow"))
            return window->nativeInterface<QNativeInterface::Private::QWaylandWindow>();
    }
    return nullptr;
}
#endif
#endif

inline std::size_t chat_wayland_display()
{
#ifdef CHAT_QT_WAYLAND_HANDLES
    if (auto *app = qGuiApp->nativeInterface<QNativeInterface::QWaylandApplication>())
        return reinterpret_cast<std::size_t>(app->display());
#endif
    return 0;
}

inline std::size_t chat_wayland_surface()
{
#ifdef CHAT_QT_WAYLAND_HANDLES
    if (auto *native = chat_wayland_window())
        return reinterpret_cast<std::size_t>(native->surface());
#endif
    return 0;
}

inline bool chat_set_wayland_token(const QString &token)
{
#ifdef CHAT_QT_WAYLAND_ACTIVATION
    auto *window = qobject_cast<QtWaylandClient::QWaylandWindow *>(chat_wayland_window());
    if (window && window->shellSurface()) {
        window->setXdgActivationToken(token);
        return true;
    }
#else
    Q_UNUSED(token);
#endif
    return false;
}
