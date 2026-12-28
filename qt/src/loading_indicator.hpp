#ifndef CHAT_QT_SRC_LOADING_INDICATOR_HPP
#define CHAT_QT_SRC_LOADING_INDICATOR_HPP

#include <QString>
#include <QWidget>

class QTimer;
class QVariantAnimation;

class loading_indicator final : public QWidget
{
   public:
    explicit loading_indicator(QWidget* parent);

    void start(QString const& text = {});
    void stop();
    QSize sizeHint() const override;
    QSize minimumSizeHint() const override;

   private:
    void paintEvent(QPaintEvent* event) override;

    QTimer* delay_;
    QVariantAnimation* spin_;
    QString text_;
};

#endif
