#ifndef CHAT_QT_SRC_READ_DETAILS_DIALOG_HPP
#define CHAT_QT_SRC_READ_DETAILS_DIALOG_HPP

#include <functional>

#include <QDialog>

class QListWidget;
class avatar_cache;
class message_model;

class read_details_dialog final : public QDialog
{
    Q_OBJECT

   public:
    read_details_dialog(message_model& messages, avatar_cache& avatars, qint64 message, std::function<bool()> conversation_active, QWidget* parent);

    bool refresh();

   private:
    message_model& messages_;
    avatar_cache& avatars_;
    qint64 message_;
    std::function<bool()> conversation_active_;
    QListWidget* list_ = nullptr;
};

#endif
