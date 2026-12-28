#include "popup_layer.hpp"

#include <QAction>
#include <QApplication>
#include <QDialog>
#include <QEasingCurve>
#include <QEvent>
#include <QKeyEvent>
#include <QMouseEvent>
#include <QPainter>
#include <QShortcut>
#include <QStyle>
#include <QVariantAnimation>

#include <algorithm>
#include <functional>

#include "motion.hpp"
#include "popup_effect.hpp"
#include "theme_manager.hpp"

namespace
{

class layer_shade final : public QWidget
{
   public:
    layer_shade(QWidget& parent, QVariantAnimation& fade, std::function<void()> dismiss) : QWidget(&parent), fade_(fade), dismiss_(std::move(dismiss))
    {
        connect(&fade_, &QVariantAnimation::valueChanged, this, qOverload<>(&QWidget::update));
    }

   protected:
    void paintEvent(QPaintEvent*) override
    {
        auto scrim = themed("scrim");
        scrim.setAlphaF(static_cast<float>(themed_opacity("scrim") * fade_.currentValue().toReal()));
        QPainter(this).fillRect(rect(), scrim);
    }

    void mousePressEvent(QMouseEvent* event) override { event->accept(); }

    void mouseReleaseEvent(QMouseEvent* event) override
    {
        event->accept();
        if (event->button() == Qt::LeftButton && rect().contains(event->position().toPoint()))
        {
            dismiss_();
        }
    }

    void wheelEvent(QWheelEvent* event) override { event->accept(); }

   private:
    QVariantAnimation& fade_;
    std::function<void()> dismiss_;
};

class popup_ghost final : public QWidget
{
   public:
    popup_ghost(QWidget& parent, QPixmap frame, QPoint position, qreal progress, int duration) : QWidget(&parent), frame_(std::move(frame))
    {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        auto const margins = popup_shadow_margins();
        origin_ = QPoint(margins.left(), margins.top());
        setGeometry(QRect(position, frame_.deviceIndependentSize().toSize()).marginsAdded(margins));
        animation_.setDuration(duration);
        animation_.setStartValue(progress);
        animation_.setEndValue(0.0);
        animation_.setEasingCurve(QEasingCurve::InCubic);
        connect(&animation_,
                &QVariantAnimation::valueChanged,
                this,
                [this](QVariant const& value)
                {
                    progress_ = value.toReal();
                    update();
                });
        connect(&animation_, &QVariantAnimation::finished, this, &QObject::deleteLater);
        progress_ = progress;
        show();
        raise();
        animation_.start();
    }

   protected:
    void paintEvent(QPaintEvent*) override
    {
        QPainter painter(this);
        paint_popup(painter, frame_, origin_, progress_);
    }

   private:
    QPixmap frame_;
    QPoint origin_;
    qreal progress_ = 1.0;
    QVariantAnimation animation_;
};

bool inside(QWidget const& outer, QWidget const* widget) { return widget && (widget == &outer || outer.isAncestorOf(widget)); }
}

popup_layer::popup_layer(QWidget& host) : QWidget(&host), host_(host)
{
    setObjectName(QStringLiteral("popupLayer"));
    fade_ = new QVariantAnimation(this);
    fade_->setStartValue(0.0);
    fade_->setEndValue(1.0);
    connect(fade_,
            &QVariantAnimation::finished,
            this,
            [this]
            {
                if (fade_->direction() == QAbstractAnimation::Backward && !top())
                {
                    hide();
                }
            });
    shade_ = new layer_shade(*this,
                             *fade_,
                             [this]
                             {
                                 if (auto* dialog = top())
                                 {
                                     dialog->close();
                                 }
                             });
    setGeometry(host_.rect());
    shade_->setGeometry(rect());
    hide();
    host_.installEventFilter(this);
    qApp->installEventFilter(this);
    connect(qApp, &QApplication::focusChanged, this, &popup_layer::focus_moved);
}

void popup_layer::focus_moved(QWidget* old, QWidget* now)
{
    if (!now)
    {
        return;
    }
    if (!isAncestorOf(now))
    {
        outside_focus_ = now;
        return;
    }
    if (!now->isVisible() && old && old->isVisible())
    {
        old->setFocus(Qt::OtherFocusReason);
    }
}

popup_layer::~popup_layer()
{
    for (auto* dialog : owners_.keys())
    {
        disconnect(dialog, nullptr, this, nullptr);
        dialog->removeEventFilter(this);
    }
    qApp->removeEventFilter(this);
    host_.removeEventFilter(this);
}

popup_layer* popup_layer::find(QWidget const& anchor)
{
    auto const* root = &anchor;
    while (root->parentWidget())
    {
        root = root->parentWidget();
    }
    return root->findChild<popup_layer*>();
}

void popup_layer::present(QDialog& dialog)
{
    auto* origin = dialog.parentWidget();
    dialog.setParent(this, Qt::SubWindow);
    dialog.hide();
    dialog.setAttribute(Qt::WA_StyledBackground);
    dialog.setGraphicsEffect(new popup_effect(&dialog));
    dialog.installEventFilter(this);
    if (auto* focused = window()->focusWidget(); focused && !isAncestorOf(focused))
    {
        return_focus_.insert(&dialog, focused);
    }
    owners_.insert(&dialog, origin);
    if (origin && origin != this)
    {
        connect(origin, &QObject::destroyed, &dialog, [&dialog] { delete &dialog; });
    }
    connect(&dialog,
            &QObject::destroyed,
            this,
            [this, raw = &dialog]
            {
                owners_.remove(static_cast<QDialog*>(raw));
                closed(static_cast<QDialog*>(raw));
            });
}

QDialog* popup_layer::top() const
{
    for (auto it = stack_.crbegin(); it != stack_.crend(); ++it)
    {
        if (*it)
        {
            return *it;
        }
    }
    return nullptr;
}

QList<QDialog*> popup_layer::owned_by(QWidget const& owner) const
{
    auto const dialogs = owners_.keys();
    auto holder_of = [&dialogs](QWidget const* widget) -> QDialog*
    {
        auto const it = std::ranges::find_if(dialogs, [widget](QDialog* candidate) { return inside(*candidate, widget); });
        return it == dialogs.cend() ? nullptr : *it;
    };
    QList<std::pair<qsizetype, QDialog*>> found;
    for (auto* dialog : dialogs)
    {
        QWidget const* link = owners_.value(dialog);
        for (qsizetype depth = 1; link && depth <= dialogs.size(); ++depth)
        {
            if (inside(owner, link))
            {
                found.append({depth, dialog});
                break;
            }
            auto* holder = holder_of(link);
            link = holder ? owners_.value(holder).data() : nullptr;
        }
    }
    std::ranges::stable_sort(found, {}, &std::pair<qsizetype, QDialog*>::first);
    QList<QDialog*> result;
    for (auto const& entry : found)
    {
        result.append(entry.second);
    }
    return result;
}

bool popup_layer::eventFilter(QObject* watched, QEvent* event)
{
    if (watched == &host_ && event->type() == QEvent::Resize)
    {
        setGeometry(host_.rect());
        shade_->setGeometry(rect());
        for (auto const& dialog : stack_)
        {
            if (dialog)
            {
                place(*dialog);
            }
        }
        return false;
    }
    if (event->type() == QEvent::Shortcut)
    {
        return blocks_shortcut(watched);
    }
    auto* dialog = qobject_cast<QDialog*>(watched);
    if (!dialog || dialog->parentWidget() != this)
    {
        return false;
    }
    switch (event->type())
    {
        case QEvent::ShowToParent:
            opened(*dialog);
            break;
        case QEvent::HideToParent:
        {
            auto const was_open = stack_.contains(dialog);
            closed(dialog);
            if (was_open)
            {
                leave(*dialog);
            }
            break;
        }
        case QEvent::Resize:
        case QEvent::Move:
            if (stack_.contains(dialog))
            {
                place(*dialog);
            }
            break;
        default:
            break;
    }
    return false;
}

void popup_layer::keyPressEvent(QKeyEvent* event) { event->accept(); }

void popup_layer::opened(QDialog& dialog)
{
    if (stack_.contains(&dialog))
    {
        return;
    }
    auto const first = top() == nullptr;
    auto const shade = isVisible() ? fade_->currentValue().toReal() : 0.0;
    auto* focused = QApplication::focusWidget();
    auto const nested = focused && focused->isVisible() && isAncestorOf(focused) && !inside(dialog, focused);
    auto const outside = focused && !isAncestorOf(focused);
    if (nested || outside)
    {
        return_focus_.insert(&dialog, focused);
    }
    else if (outside_focus_ && outside_focus_->isVisible())
    {
        return_focus_.insert(&dialog, outside_focus_);
    }
    stack_.append(&dialog);
    setGeometry(host_.rect());
    shade_->setGeometry(rect());
    show();
    raise();
    restack();
    place(dialog);
    if (first)
    {
        fade_shade(QAbstractAnimation::Forward, shade, motion::duration(motion::kStandardMs));
    }
    if (auto* effect = qobject_cast<popup_effect*>(dialog.graphicsEffect()))
    {
        effect->enter(motion::duration(motion::kStandardMs));
    }
    if (!inside(dialog, QApplication::focusWidget()))
    {
        auto* wanted = dialog.focusWidget();
        (inside(dialog, wanted) ? wanted : static_cast<QWidget*>(&dialog))->setFocus(Qt::OtherFocusReason);
    }
}

void popup_layer::closed(QDialog* dialog)
{
    auto const index = stack_.indexOf(dialog);
    if (index < 0)
    {
        stack_.removeAll(nullptr);
        restack();
        return;
    }
    stack_.removeAt(index);
    stack_.removeAll(nullptr);
    auto previous = return_focus_.take(dialog);
    restack();
    auto* next = top();
    if (next && !inside(*next, previous))
    {
        auto* wanted = next->focusWidget();
        (inside(*next, wanted) ? wanted : static_cast<QWidget*>(next))->setFocus(Qt::OtherFocusReason);
    }
    else if (previous && previous->isVisible() && previous->isEnabled())
    {
        previous->setFocus(Qt::OtherFocusReason);
    }
}

void popup_layer::restack()
{
    auto* current = top();
    if (!current)
    {
        dismiss();
        return;
    }
    for (auto const& dialog : stack_)
    {
        if (dialog)
        {
            mark_active(*dialog, dialog == current);
        }
        if (dialog && dialog != current)
        {
            dialog->raise();
        }
    }
    shade_->raise();
    current->raise();
}

void popup_layer::mark_active(QDialog& dialog, bool active)
{
    if (dialog.property("popupActive").isValid() && dialog.property("popupActive").toBool() == active)
    {
        return;
    }
    dialog.setProperty("popupActive", active);
    for (auto* bar : dialog.findChildren<QWidget*>(QStringLiteral("popupTitleBar")))
    {
        bar->style()->unpolish(bar);
        bar->style()->polish(bar);
        for (auto* child : bar->findChildren<QWidget*>())
        {
            child->style()->unpolish(child);
            child->style()->polish(child);
        }
        bar->update();
    }
}

void popup_layer::fade_shade(QAbstractAnimation::Direction direction, qreal from, int duration)
{
    auto const closing = direction == QAbstractAnimation::Backward;
    setAttribute(Qt::WA_TransparentForMouseEvents, closing);
    shade_->setAttribute(Qt::WA_TransparentForMouseEvents, closing);
    fade_->stop();
    fade_->setDirection(direction);
    fade_->setDuration(duration);
    fade_->start();
    fade_->setCurrentTime(qRound(from * duration));
}

void popup_layer::dismiss()
{
    auto const duration = motion::duration(motion::kFastMs);
    if (!isVisible() || duration == 0)
    {
        fade_->stop();
        hide();
        return;
    }
    if (fade_->direction() != QAbstractAnimation::Backward || fade_->state() != QAbstractAnimation::Running)
    {
        fade_shade(QAbstractAnimation::Backward, fade_->currentValue().toReal(), duration);
    }
}

void popup_layer::leave(QDialog& dialog)
{
    auto const duration = motion::duration(motion::kFastMs);
    auto const* effect = qobject_cast<popup_effect*>(dialog.graphicsEffect());
    if (duration == 0 || !effect || effect->last_frame().isNull())
    {
        return;
    }
    new popup_ghost(*this, effect->last_frame(), dialog.pos(), effect->progress(), duration);
}

void popup_layer::place(QDialog& dialog)
{
    auto const margin = chat_theme::metrics().popup.margin;
    auto const area = rect().adjusted(margin, margin, -margin, -margin);
    auto size = dialog.size();
    if (size.height() > area.height())
    {
        size.setHeight(std::max(dialog.minimumHeight(), area.height()));
    }
    if (size.width() > area.width())
    {
        size.setWidth(std::max(dialog.minimumWidth(), area.width()));
    }
    if (size != dialog.size())
    {
        dialog.resize(size);
    }
    QPoint const target(std::max(area.left(), area.center().x() - dialog.width() / 2 + 1),
                        std::max(area.top(), area.center().y() - dialog.height() / 2 + 1));
    if (dialog.pos() != target)
    {
        dialog.move(target);
    }
}

bool popup_layer::blocks_shortcut(QObject* receiver) const
{
    auto* current = top();
    if (!current)
    {
        return false;
    }
    QList<QObject*> owners;
    if (auto* shortcut = qobject_cast<QShortcut*>(receiver))
    {
        owners.append(shortcut->parent());
    }
    else if (auto* action = qobject_cast<QAction*>(receiver))
    {
        owners = action->associatedObjects();
    }
    auto blocked = false;
    for (auto* owner : owners)
    {
        auto* widget = qobject_cast<QWidget*>(owner);
        if (!widget)
        {
            continue;
        }
        if (inside(*current, widget) || widget->window() != window())
        {
            return false;
        }
        blocked = true;
    }
    return blocked;
}

QList<QDialog*> owned_dialogs(QWidget const& owner)
{
    auto result = owner.findChildren<QDialog*>();
    if (auto const* layer = popup_layer::find(owner))
    {
        for (auto* dialog : layer->owned_by(owner))
        {
            if (!result.contains(dialog))
            {
                result.append(dialog);
            }
        }
    }
    return result;
}
