#include "toggle_switch.hpp"

#include <QPainter>

#include "keyboard_focus.hpp"
#include "theme_manager.hpp"

toggle_switch::toggle_switch(QWidget* parent) : QAbstractButton(parent)
{
    setCheckable(true);
    setCursor(Qt::PointingHandCursor);
    setFixedSize(chat_theme::metrics().dialog.toggle_width, chat_theme::metrics().dialog.toggle_height);
}

void toggle_switch::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    auto track = themed(isChecked() ? "accent" : "border_strong");
    if (!isChecked())
    {
        track.setAlphaF(0.45f);
    }
    if (!isEnabled())
    {
        track.setAlphaF(track.alphaF() * 0.5f);
    }
    painter.setBrush(track);
    painter.drawRoundedRect(rect(), height() / 2.0, height() / 2.0);
    auto const knob = height() - 6;
    painter.setBrush(themed("surface"));
    painter.drawEllipse(QRect(isChecked() ? width() - knob - 3 : 3, 3, knob, knob));
    if (keyboard_focused(*this))
    {
        painter.setPen(QPen(themed("focus"), 1.5));
        painter.setBrush(Qt::NoBrush);
        painter.drawRoundedRect(QRectF(rect()).adjusted(0.75, 0.75, -0.75, -0.75), height() / 2.0, height() / 2.0);
    }
}
