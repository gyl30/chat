#ifndef CHAT_QT_SRC_SMOOTH_SCROLL_HPP
#define CHAT_QT_SRC_SMOOTH_SCROLL_HPP

#include <QObject>
#include <QVariantAnimation>

class QAbstractScrollArea;
class QScrollBar;
class QWheelEvent;

class smooth_scroll final : public QObject
{
    Q_OBJECT

   public:
    static void attach(QAbstractScrollArea& area);

   private:
    explicit smooth_scroll(QAbstractScrollArea& area);

    bool eventFilter(QObject* object, QEvent* event) override;
    bool wheel(QWheelEvent const& event);
    void animate_to(int target);

    QAbstractScrollArea& area_;
    QVariantAnimation animation_;
    int target_ = 0;
    int last_value_ = 0;
};

#endif
