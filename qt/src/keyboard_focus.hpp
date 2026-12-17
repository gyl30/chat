#ifndef CHAT_QT_SRC_KEYBOARD_FOCUS_HPP
#define CHAT_QT_SRC_KEYBOARD_FOCUS_HPP

#include <QObject>

class QWidget;

bool keyboard_focused(QWidget const& widget);

class keyboard_focus final : public QObject
{
   public:
    static void install();

   protected:
    bool eventFilter(QObject* watched, QEvent* event) override;

   private:
    keyboard_focus();
};

#endif
