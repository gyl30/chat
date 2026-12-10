#ifndef CHAT_QT_SRC_PINNED_MESSAGE_BUTTON_HPP
#define CHAT_QT_SRC_PINNED_MESSAGE_BUTTON_HPP

#include <QPushButton>
#include <QStyle>
#include <QStyleOptionButton>
#include <QStylePainter>

#include "emoji_text.hpp"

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

#endif
