#include "pinned_message_bar.hpp"

#include <QHBoxLayout>
#include <QPushButton>
#include <QStyleOptionButton>
#include <QStylePainter>
#include <QToolButton>

#include "emoji_text.hpp"

namespace
{
class pinned_message_button final : public QPushButton
{
   public:
    using QPushButton::QPushButton;

   protected:
    void paintEvent(QPaintEvent*) override
    {
        QStyleOptionButton option;
        initStyleOption(&option);
        QStylePainter painter(this);
        painter.drawControl(QStyle::CE_PushButtonBevel, option);
        auto contents = style()->subElementRect(QStyle::SE_PushButtonContents, &option, this);
        if (option.state & (QStyle::State_Sunken | QStyle::State_On))
        {
            contents.translate(style()->pixelMetric(QStyle::PM_ButtonShiftHorizontal, &option, this),
                               style()->pixelMetric(QStyle::PM_ButtonShiftVertical, &option, this));
        }
        auto displayed = text();
        displayed.replace(QStringLiteral("&&"), QStringLiteral("&"));
        paint_emoji_line(
            painter, contents, displayed, font(), option.palette.color(isEnabled() ? QPalette::Active : QPalette::Disabled, QPalette::ButtonText));
        if (option.state & QStyle::State_HasFocus)
        {
            QStyleOptionFocusRect focus;
            focus.QStyleOption::operator=(option);
            focus.rect = style()->subElementRect(QStyle::SE_PushButtonFocusRect, &option, this);
            focus.backgroundColor = option.palette.color(QPalette::Button);
            painter.drawPrimitive(QStyle::PE_FrameFocusRect, focus);
        }
    }
};

}

pinned_message_bar::pinned_message_bar(QWidget* parent) : QWidget(parent)
{
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(16, 0, 12, 0);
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
    message_->setToolTip(summary);
}

void pinned_message_bar::hide_pinned(bool enabled)
{
    setVisible(false);
    message_->setVisible(false);
    unpin_->setVisible(false);
    message_->setEnabled(enabled);
    unpin_->setEnabled(enabled);
}
