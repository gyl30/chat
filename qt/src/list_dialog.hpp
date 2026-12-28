#ifndef CHAT_QT_SRC_LIST_DIALOG_HPP
#define CHAT_QT_SRC_LIST_DIALOG_HPP

#include <QDialog>

class QHBoxLayout;
class QPushButton;

class list_dialog final : public QDialog
{
    Q_OBJECT

   public:
    list_dialog(QString const& title, QString const& name, QWidget& host);

    void set_content(QWidget& content);
    QPushButton* add_button(QString const& text, QString const& name);
    void present();

   private:
    QWidget& host_;
    QHBoxLayout* footer_ = nullptr;
};

#endif
