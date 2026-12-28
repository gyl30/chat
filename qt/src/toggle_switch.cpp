#include "toggle_switch.hpp"

#include <QLinearGradient>
#include <QPainter>

#include "keyboard_focus.hpp"
#include "theme_manager.hpp"

toggle_switch::toggle_switch(QWidget* parent) : QAbstractButton(parent)
{
    setCheckable(true);
    setCursor(Qt::PointingHandCursor);
    setAttribute(Qt::WA_Hover);
    setFixedSize(chat_theme::metrics().dialog.toggle_width, chat_theme::metrics().dialog.toggle_height);
}

void toggle_switch::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    if (chat_theme::metrics().dialog.toggle_checkbox)
    {
        paint_checkbox(painter);
        return;
    }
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

void toggle_switch::paint_checkbox(QPainter& painter)
{
    auto const side = chat_theme::metrics().dialog.checkbox;
    QRectF const box(width() - side - 0.5, (height() - side) / 2.0 + 0.5, side, side);
    auto border = themed(keyboard_focused(*this) || underMouse() ? "focus" : "input_border");
    auto face = themed("surface");
    if (!isEnabled())
    {
        border = themed("border");
        face = themed("subtle");
    }
    QLinearGradient fill(box.topLeft(), box.bottomRight());
    fill.setColorAt(0, face.darker(112));
    fill.setColorAt(1, face);
    painter.setPen(QPen(border, 1));
    painter.setBrush(fill);
    painter.drawRect(box);
    if (!isChecked())
    {
        return;
    }
    auto mark = themed(isEnabled() ? "check_mark" : "text_muted");
    painter.setPen(QPen(mark, side / 6.5, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    painter.setBrush(Qt::NoBrush);
    QPolygonF const tick{{box.left() + side * 0.25, box.top() + side * 0.5},
                         {box.left() + side * 0.43, box.top() + side * 0.7},
                         {box.left() + side * 0.77, box.top() + side * 0.3}};
    painter.drawPolyline(tick);
}
