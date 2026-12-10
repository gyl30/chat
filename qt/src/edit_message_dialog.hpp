#ifndef CHAT_QT_SRC_EDIT_MESSAGE_DIALOG_HPP
#define CHAT_QT_SRC_EDIT_MESSAGE_DIALOG_HPP

#include <functional>

#include <QDialog>
#include <QPersistentModelIndex>
#include <QString>

class QLabel;
class QPlainTextEdit;
class QPushButton;

class edit_message_dialog final : public QDialog
{
    Q_OBJECT

   public:
    edit_message_dialog(QPersistentModelIndex target,
                        std::function<QString()> unavailable_reason,
                        std::function<QString()> send_blocker,
                        QWidget* parent);

   public slots:
    void refresh();

   signals:
    void saved(QString text);

   private:
    bool target_available();
    bool can_save();
    void submit();

    QPersistentModelIndex target_;
    std::function<QString()> unavailable_reason_;
    std::function<QString()> send_blocker_;
    QString original_text_;
    qint64 original_edited_at_;
    QPlainTextEdit* editor_ = nullptr;
    QLabel* status_ = nullptr;
    QPushButton* save_ = nullptr;
};

#endif
