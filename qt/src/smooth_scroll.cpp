#include "smooth_scroll.hpp"
#include <QAbstractItemView>
#include <QAbstractScrollArea>
#include <QApplication>
#include <QEasingCurve>
#include <QScrollBar>
#include <QWheelEvent>
#include <algorithm>

#include "motion.hpp"

namespace
{
constexpr int kWheelStep = 120;
}

void smooth_scroll::attach(QAbstractScrollArea& area)
{
    if (auto const* view = qobject_cast<QAbstractItemView*>(&area); view && view->verticalScrollMode() != QAbstractItemView::ScrollPerPixel)
    {
        return;
    }
    new smooth_scroll(area);
}

smooth_scroll::smooth_scroll(QAbstractScrollArea& area) : QObject(&area), area_(area)
{
    animation_.setDuration(motion::kStandardMs);
    animation_.setEasingCurve(QEasingCurve::OutCubic);
    connect(&animation_,
            &QVariantAnimation::valueChanged,
            this,
            [this](QVariant const& value)
            {
                if (animation_.state() != QAbstractAnimation::Running)
                {
                    return;
                }
                auto* bar = area_.verticalScrollBar();
                if (bar->value() != last_value_)
                {
                    animation_.stop();
                    return;
                }
                last_value_ = value.toInt();
                bar->setValue(last_value_);
            });
    area_.viewport()->installEventFilter(this);
}

bool smooth_scroll::eventFilter(QObject* object, QEvent* event)
{
    if (object == area_.viewport() && event->type() == QEvent::Wheel)
    {
        return wheel(*static_cast<QWheelEvent*>(event));
    }
    return QObject::eventFilter(object, event);
}

bool smooth_scroll::wheel(QWheelEvent const& event)
{
    auto* bar = area_.verticalScrollBar();
    if (motion::reduced() || event.source() != Qt::MouseEventNotSynthesized || !event.pixelDelta().isNull() || event.modifiers() != Qt::NoModifier || event.angleDelta().x() != 0
        || event.angleDelta().y() == 0 || bar->maximum() <= bar->minimum())
    {
        return false;
    }
    auto const up = event.angleDelta().y() > 0;
    auto const following = animation_.state() == QAbstractAnimation::Running && bar->value() == last_value_;
    auto const base = following ? target_ : bar->value();
    if ((up && base <= bar->minimum()) || (!up && base >= bar->maximum()))
    {
        return false;
    }
    auto const lines = std::max(1, QApplication::wheelScrollLines());
    auto const distance = event.angleDelta().y() * bar->singleStep() * lines / kWheelStep;
    animate_to(std::clamp(base - distance, bar->minimum(), bar->maximum()));
    return true;
}

void smooth_scroll::animate_to(int target)
{
    target_ = target;
    last_value_ = area_.verticalScrollBar()->value();
    animation_.stop();
    animation_.setStartValue(last_value_);
    animation_.setEndValue(target_);
    animation_.start();
}
