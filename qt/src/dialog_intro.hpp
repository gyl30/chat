#ifndef CHAT_QT_SRC_DIALOG_INTRO_HPP
#define CHAT_QT_SRC_DIALOG_INTRO_HPP

#include <QWidget>

class QLabel;

class dialog_intro final : public QWidget
{
   public:
    dialog_intro(QStringView icon, QString text, QString hint, QWidget* parent);

    void set_message(QString text, QString hint = {}, bool error = false);
    void reset();
    QString text() const;

   private:
    void refresh_icon();

    QString icon_name_;
    QString text_;
    QString hint_;
    QLabel* icon_ = nullptr;
    QLabel* message_ = nullptr;
    QLabel* detail_ = nullptr;
};

#endif
