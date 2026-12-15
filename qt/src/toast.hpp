#ifndef CHAT_QT_SRC_TOAST_HPP
#define CHAT_QT_SRC_TOAST_HPP

#include <QFrame>

class QGraphicsOpacityEffect;
class QPropertyAnimation;
class QTimer;
class feedback_label;

enum class toast_kind
{
    kInfo,
    kError,
};

class toast final : public QFrame
{
    Q_OBJECT

   public:
    explicit toast(QWidget& host);

    void show_message(QString message, toast_kind kind);
    QString text() const;

   protected:
    bool eventFilter(QObject* watched, QEvent* event) override;
    void enterEvent(QEnterEvent* event) override;
    void leaveEvent(QEvent* event) override;

   private:
    void place();
    void fade(qreal target);

    QWidget& host_;
    feedback_label* label_ = nullptr;
    QGraphicsOpacityEffect* opacity_ = nullptr;
    QPropertyAnimation* animation_ = nullptr;
    QTimer* hold_ = nullptr;
};

#endif
