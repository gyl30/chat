#include "pinned_message_bar.hpp"

#include <QHBoxLayout>
#include <QPushButton>
#include <QToolButton>

#include "pinned_message_button.hpp"
#include "theme_metrics.hpp"

pinned_message_bar::pinned_message_bar(QWidget* parent) : QWidget(parent)
{
    setObjectName(QStringLiteral("pinnedMessageBar"));
    setAttribute(Qt::WA_StyledBackground);
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().chat.pinned_margins);
    message_ = new pinned_message_button(this);
    message_->setObjectName(QStringLiteral("pinnedMessageButton"));
    message_->setFlat(true);
    message_->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    message_->setCursor(Qt::PointingHandCursor);
    unpin_ = new QToolButton(this);
    unpin_->setObjectName(QStringLiteral("unpinMessageButton"));
    unpin_->setText(QStringLiteral("取消置顶消息"));
    layout->addWidget(message_, 1);
    layout->addWidget(unpin_);
    hide();
    connect(message_, &QPushButton::clicked, this, &pinned_message_bar::jump_requested);
    connect(unpin_, &QToolButton::clicked, this, &pinned_message_bar::unpin_requested);
}

void pinned_message_bar::show_pinned(QString const& summary, bool can_unpin, bool enabled)
{
    setVisible(true);
    message_->setVisible(true);
    unpin_->setVisible(can_unpin);
    message_->setEnabled(enabled);
    unpin_->setEnabled(enabled);
    message_->setText(QString(summary).replace(QLatin1Char('&'), QStringLiteral("&&")));
}

void pinned_message_bar::hide_pinned(bool enabled)
{
    setVisible(false);
    message_->setVisible(false);
    unpin_->setVisible(false);
    message_->setEnabled(enabled);
    unpin_->setEnabled(enabled);
}
