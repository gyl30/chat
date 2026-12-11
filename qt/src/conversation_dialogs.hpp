#ifndef CHAT_QT_SRC_CONVERSATION_DIALOGS_HPP
#define CHAT_QT_SRC_CONVERSATION_DIALOGS_HPP

#include <functional>

#include <QObject>
#include <QString>

class chat_widget;
class client_bridge;
class QWidget;

class conversation_dialogs final : public QObject
{
    Q_OBJECT

   public:
    conversation_dialogs(client_bridge& client, chat_widget& chat, QWidget& host, std::function<bool()> online);

    void show_group_details(qint64 conversation, qint64 self_user, QString const& title, bool requests);
    void show_message_search(qint64 conversation, qint64 self_user, bool group, QString const& title, QString const& query);
    void show_chat_history(qint64 conversation, QString const& title, int category);
    void show_attachment(qint64 conversation, qint64 message, QString filename, bool preview, QWidget* parent);

   private:
    client_bridge& client_;
    chat_widget& chat_;
    QWidget& host_;
    std::function<bool()> online_;
};

#endif
