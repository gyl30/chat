#include "keyboard_focus.hpp"

#include <QApplication>
#include <QEvent>
#include <QFocusEvent>
#include <QStyle>
#include <QWidget>

namespace
{
constexpr auto kProperty = "keyboardFocus";

bool is_keyboard_reason(Qt::FocusReason reason)
{
    return reason == Qt::TabFocusReason || reason == Qt::BacktabFocusReason || reason == Qt::ShortcutFocusReason;
}

void set_keyboard_focus(QWidget* widget, bool on)
{
    if (widget->property(kProperty).toBool() == on)
    {
        return;
    }
    widget->setProperty(kProperty, on);
    widget->style()->unpolish(widget);
    widget->style()->polish(widget);
    widget->update();
}
}

bool keyboard_focused(QWidget const& widget)
{
    return widget.hasFocus() && widget.property(kProperty).toBool();
}

keyboard_focus::keyboard_focus() : QObject(qApp)
{
    qApp->installEventFilter(this);
}

void keyboard_focus::install()
{
    static keyboard_focus* instance = new keyboard_focus();
    static_cast<void>(instance);
}

bool keyboard_focus::eventFilter(QObject* watched, QEvent* event)
{
    if (!watched->isWidgetType())
    {
        return false;
    }
    auto* widget = static_cast<QWidget*>(watched);
    switch (event->type())
    {
        case QEvent::FocusIn:
            set_keyboard_focus(widget, is_keyboard_reason(static_cast<QFocusEvent*>(event)->reason()));
            break;
        case QEvent::FocusOut:
        case QEvent::MouseButtonPress:
            set_keyboard_focus(widget, false);
            break;
        default:
            break;
    }
    return false;
}
