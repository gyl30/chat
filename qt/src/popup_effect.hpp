#ifndef CHAT_QT_SRC_POPUP_EFFECT_HPP
#define CHAT_QT_SRC_POPUP_EFFECT_HPP

#include <QGraphicsEffect>
#include <QMargins>
#include <QPixmap>
#include <QVariantAnimation>

class QPainter;

class popup_effect final : public QGraphicsEffect
{
    Q_OBJECT

   public:
    explicit popup_effect(QObject* parent = nullptr);

    void enter(int duration);
    qreal progress() const;
    QPixmap last_frame() const;

   protected:
    QRectF boundingRectFor(QRectF const& rect) const override;
    void draw(QPainter* painter) override;

   private:
    void set_progress(qreal progress);

    qreal progress_ = 1.0;
    QPixmap frame_;
    QVariantAnimation animation_;
};

QMargins popup_shadow_margins();
void paint_popup(QPainter& painter, QPixmap const& content, QPointF origin, qreal progress);

#endif
