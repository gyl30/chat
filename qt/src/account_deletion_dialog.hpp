#ifndef CHAT_QT_SRC_ACCOUNT_DELETION_DIALOG_HPP
#define CHAT_QT_SRC_ACCOUNT_DELETION_DIALOG_HPP

#include <QDialog>

class client_bridge;
class feedback_label;
class QLineEdit;
class QPushButton;

class account_deletion_dialog final : public QDialog
{
   public:
    account_deletion_dialog(client_bridge& client, QWidget* parent);

   private:
    void submit();
    void finish(QString const& error);
    void update_actions();

    client_bridge& client_;
    QLineEdit* password_;
    feedback_label* status_;
    QPushButton* confirm_;
    bool pending_ = false;
};

#endif
