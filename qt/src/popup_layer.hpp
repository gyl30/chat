#ifndef CHAT_QT_SRC_POPUP_LAYER_HPP
#define CHAT_QT_SRC_POPUP_LAYER_HPP

#include <QAbstractAnimation>
#include <QHash>
#include <QList>
#include <QPointer>
#include <QWidget>

class QDialog;
class QVariantAnimation;

class popup_layer final : public QWidget
{
    Q_OBJECT

   public:
    explicit popup_layer(QWidget& host);
    ~popup_layer() override;

    static popup_layer* find(QWidget const& anchor);
    void present(QDialog& dialog);
    QDialog* top() const;
    QList<QDialog*> owned_by(QWidget const& owner) const;

   protected:
    bool eventFilter(QObject* watched, QEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;

   private:
    static void mark_active(QDialog& dialog, bool active);
    void opened(QDialog& dialog);
    void closed(QDialog* dialog);
    void restack();
    void dismiss();
    void leave(QDialog& dialog);
    void fade_shade(QAbstractAnimation::Direction direction, qreal from, int duration);
    void place(QDialog& dialog);
    bool blocks_shortcut(QObject* receiver) const;
    void focus_moved(QWidget* old, QWidget* now);

    QWidget& host_;
    QWidget* shade_ = nullptr;
    QVariantAnimation* fade_ = nullptr;
    QList<QPointer<QDialog>> stack_;
    QHash<QDialog*, QPointer<QWidget>> return_focus_;
    QPointer<QWidget> outside_focus_;
    QHash<QDialog*, QPointer<QWidget>> owners_;
};

QList<QDialog*> owned_dialogs(QWidget const& owner);

#endif
