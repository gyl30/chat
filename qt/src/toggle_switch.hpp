#ifndef CHAT_QT_SRC_TOGGLE_SWITCH_HPP
#define CHAT_QT_SRC_TOGGLE_SWITCH_HPP

#include <QAbstractButton>

class QPainter;

class toggle_switch final : public QAbstractButton
{
   public:
    explicit toggle_switch(QWidget* parent = nullptr);

   protected:
    void paintEvent(QPaintEvent* event) override;

   private:
    void paint_checkbox(QPainter& painter);
};

#endif
