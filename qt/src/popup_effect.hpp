#ifndef CHAT_QT_SRC_POPUP_EFFECT_HPP
#define CHAT_QT_SRC_POPUP_EFFECT_HPP

#include <QGraphicsEffect>
#include <QVariantAnimation>

class QPainter;

class popup_effect final : public QGraphicsEffect
{
    Q_OBJECT

   public:
    explicit popup_effect(QObject* parent = nullptr);

    void enter(int duration);

   protected:
    QRectF boundingRectFor(QRectF const& rect) const override;
    void draw(QPainter* painter) override;

   private:
    void set_progress(qreal progress);

    qreal progress_ = 1.0;
    QVariantAnimation animation_;
};

#endif
