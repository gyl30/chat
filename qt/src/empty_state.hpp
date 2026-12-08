#ifndef CHAT_QT_SRC_EMPTY_STATE_HPP
#define CHAT_QT_SRC_EMPTY_STATE_HPP

#include <QWidget>

class QLabel;

class empty_state final : public QWidget
{
   public:
    explicit empty_state(QWidget& viewport, QString name = {});
    void set_message(QString const& text = {}, QStringView icon = {}, QString const& hint = {});

   private:
    bool eventFilter(QObject* watched, QEvent* event) override;
    void refresh_icon();

    QLabel* icon_;
    QLabel* text_;
    QLabel* hint_;
    QString glyph_;
};

#endif
