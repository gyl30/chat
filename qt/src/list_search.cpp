#include "list_search.hpp"

#include <QAbstractItemView>
#include <QKeyEvent>
#include <QLineEdit>

list_search::list_search(QLineEdit& field,
                         QAbstractItemView& view,
                         std::function<QModelIndex()> first,
                         std::function<void(QModelIndex const&)> activate)
    : QObject(&field), field_(field), view_(view), first_(std::move(first)), activate_(std::move(activate))
{
    field_.installEventFilter(this);
    view_.installEventFilter(this);
}

bool list_search::eventFilter(QObject* object, QEvent* event)
{
    if (event->type() != QEvent::KeyPress)
    {
        return QObject::eventFilter(object, event);
    }
    auto const* key = static_cast<QKeyEvent*>(event);
    if (key->modifiers() != Qt::NoModifier && key->modifiers() != Qt::KeypadModifier)
    {
        return QObject::eventFilter(object, event);
    }
    if (object == &field_)
    {
        auto const first = first_();
        if (!first.isValid())
        {
            return QObject::eventFilter(object, event);
        }
        if (key->key() == Qt::Key_Down)
        {
            view_.setCurrentIndex(first);
            view_.setFocus(Qt::TabFocusReason);
            return true;
        }
        if (key->key() == Qt::Key_Return || key->key() == Qt::Key_Enter)
        {
            activate_(first);
            return true;
        }
    }
    else if (object == &view_ && key->key() == Qt::Key_Up && view_.currentIndex() == first_())
    {
        field_.setFocus(Qt::BacktabFocusReason);
        return true;
    }
    return QObject::eventFilter(object, event);
}
