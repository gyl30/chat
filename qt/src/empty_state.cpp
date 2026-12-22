#include "empty_state.hpp"
#include "icons.hpp"
#include "loading_indicator.hpp"
#include "theme_manager.hpp"

#include <QEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QPushButton>
#include <QVBoxLayout>

namespace
{
}

empty_state::empty_state(QWidget& viewport, QString name) : QWidget(&viewport)
{
    setObjectName(name.isEmpty() ? QStringLiteral("emptyState") : std::move(name));
    setAttribute(Qt::WA_TransparentForMouseEvents);
    setFocusPolicy(Qt::NoFocus);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().dialog.empty_margins);
    layout->setSpacing(chat_theme::metrics().dialog.empty_spacing);
    layout->addStretch(2);
    icon_ = new QLabel(this);
    layout->addWidget(icon_, 0, Qt::AlignHCenter);
    text_ = new QLabel(this);
    text_->setObjectName(QStringLiteral("emptyStateText"));
    hint_ = new QLabel(this);
    hint_->setObjectName(QStringLiteral("emptyStateHint"));
    for (auto* label : {text_, hint_})
    {
        label->setTextFormat(Qt::PlainText);
        label->setWordWrap(true);
        label->setAlignment(Qt::AlignCenter);
        layout->addWidget(label);
    }
    slot_ = new QWidget(this);
    slot_->hide();
    layout->addSpacing(chat_theme::metrics().dialog.empty_action_gap);
    layout->addWidget(slot_);
    loading_ = new loading_indicator(this);
    layout->addWidget(loading_);
    layout->addStretch(3);
    actions_ = new QWidget(&viewport);
    actions_->setObjectName(QStringLiteral("emptyStateActions"));
    action_row_ = new QHBoxLayout(actions_);
    action_row_->setContentsMargins(0, 0, 0, 0);
    action_row_->setSpacing(chat_theme::metrics().dialog.empty_action_gap);
    actions_->hide();
    viewport.installEventFilter(this);
    setGeometry(viewport.rect());
    hide();
    connect(&theme_manager::instance(), &theme_manager::changed, this, &empty_state::refresh_icon);
}

QPushButton* empty_state::add_action(QString const& text, QString const& name)
{
    auto* button = new QPushButton(text, actions_);
    button->setObjectName(name);
    button->setProperty("dialogFooterButton", true);
    button->setAccessibleName(text);
    button->setAutoDefault(false);
    button->setCursor(Qt::PointingHandCursor);
    action_row_->addWidget(button);
    actions_->adjustSize();
    slot_->setFixedHeight(actions_->sizeHint().height());
    return button;
}

void empty_state::place_actions()
{
    if (actions_->isHidden())
    {
        return;
    }
    layout()->activate();
    auto const size = actions_->sizeHint();
    auto const top = geometry().top() + slot_->geometry().top();
    actions_->setGeometry((parentWidget()->width() - size.width()) / 2, top, size.width(), size.height());
    actions_->raise();
}

void empty_state::set_message(QString const& text, QStringView icon, QString const& hint, bool actions)
{
    loading_->stop();
    text_->setText(text);
    text_->show();
    setAccessibleName(text);
    hint_->setText(hint);
    hint_->setVisible(!hint.isEmpty());
    if (glyph_ != icon)
    {
        glyph_ = icon.toString();
        refresh_icon();
    }
    icon_->setVisible(!glyph_.isEmpty());
    setVisible(!text.isEmpty());
    auto const show_actions = actions && !text.isEmpty() && !action_row_->isEmpty();
    slot_->setVisible(show_actions);
    actions_->setVisible(show_actions);
    if (!text.isEmpty())
    {
        raise();
        place_actions();
    }
}

void empty_state::set_loading(QString const& text)
{
    for (QWidget* part : {static_cast<QWidget*>(icon_), static_cast<QWidget*>(text_), static_cast<QWidget*>(hint_), slot_, actions_})
    {
        part->hide();
    }
    setAccessibleName(text);
    loading_->start(text);
    show();
    raise();
}

void empty_state::refresh_icon()
{
    if (!glyph_.isEmpty())
    {
        auto const glyph = QSize(chat_theme::metrics().dialog.empty_glyph, chat_theme::metrics().dialog.empty_glyph);
        icon_->setPixmap(svg_icon(glyph_, themed("text_muted"), glyph).pixmap(glyph, devicePixelRatioF()));
    }
}

bool empty_state::eventFilter(QObject* watched, QEvent* event)
{
    if (watched == parentWidget() && event->type() == QEvent::Resize)
    {
        setGeometry(parentWidget()->rect());
        place_actions();
    }
    return QWidget::eventFilter(watched, event);
}
