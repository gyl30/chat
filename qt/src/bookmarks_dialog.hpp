#ifndef CHAT_QT_SRC_BOOKMARKS_DIALOG_HPP
#define CHAT_QT_SRC_BOOKMARKS_DIALOG_HPP

#include <QDialog>
#include <QSet>

#include <chat/message.hpp>

class client_bridge;
class chat_widget;
class empty_state;
class QLabel;
class QLineEdit;
class QPushButton;
class QListWidget;
class QListWidgetItem;
class QTimer;

class bookmarks_dialog final : public QDialog
{
   public:
    explicit bookmarks_dialog(client_bridge& client, chat_widget& chat, QWidget* parent);

   private:
    void refresh();
    void show_loading();
    void fetch(qint64 before);
    void set_page(quint64 request, chat::bookmark_page const& page, QString const& error);
    void update_actions();
    void locate(QListWidgetItem const& item);
    void show_menu(QPoint position);

    client_bridge& client_;
    chat_widget& chat_;
    QLineEdit* query_;
    QListWidget* results_;
    QPushButton* more_;
    QLabel* status_;
    empty_state* empty_;
    QLabel* feedback_;
    QTimer* refresh_;
    QSet<quint64> bookmark_checks_;
    quint64 request_ = 0;
    qint64 before_ = 0;
    qint64 removing_ = 0;
};

#endif
