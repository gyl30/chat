#ifndef CHAT_QT_SRC_JOIN_GROUP_DIALOG_HPP
#define CHAT_QT_SRC_JOIN_GROUP_DIALOG_HPP

#include <QDialog>
#include <QString>

class QLabel;
class QLineEdit;
class QPushButton;

class join_group_dialog final : public QDialog
{
    Q_OBJECT

   public:
    explicit join_group_dialog(QWidget* parent);
    void finish(QString const& error);

   signals:
    void join_requested(QString token);

   private:
    void submit();
    void set_pending(bool pending);

    QLineEdit* input_ = nullptr;
    QLabel* problem_ = nullptr;
    QPushButton* join_ = nullptr;
    bool pending_ = false;
};

#endif
