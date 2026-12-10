#ifndef CHAT_QT_SRC_REGISTRATION_DIALOG_HPP
#define CHAT_QT_SRC_REGISTRATION_DIALOG_HPP

#include <functional>

#include <QDialog>

class QLineEdit;
class QPushButton;
class feedback_label;

class registration_dialog final : public QDialog
{
    Q_OBJECT

   public:
    registration_dialog(std::function<QString()> precondition_error, QWidget* parent);

    void start();
    void finish();
    void apply_input_font();
    void set_busy(bool busy);
    void set_status(QString const& text);
    void show_error(QString message);

   signals:
    void submitted(QString username, QString password);
    void invalid_input(QString message);

   private:
    void submit();
    void clear_fields();

    std::function<QString()> precondition_error_;
    QLineEdit* username_ = nullptr;
    QLineEdit* password_ = nullptr;
    QLineEdit* confirm_ = nullptr;
    QPushButton* submit_button_ = nullptr;
    QPushButton* cancel_button_ = nullptr;
    feedback_label* status_ = nullptr;
};

#endif
