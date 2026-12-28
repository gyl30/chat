#ifndef CHAT_QT_SRC_OUTGOING_QUEUE_HPP
#define CHAT_QT_SRC_OUTGOING_QUEUE_HPP

#include <QList>
#include <QObject>
#include <QPixmap>
#include <QString>
#include <chat/client.hpp>

#include "conversation_data.hpp"
#include "file_presentation.hpp"
#include "message_data.hpp"

struct outgoing_item
{
    qint64 client_id = 0;
    qint64 conversation = 0;
    QString text;
    chat::text_options options{};
    QString filename;
    QString path;
    QString caption;
    std::optional<voice_data> voice;
    qint64 size = 0;
    quoted_message_data reply;
    qint64 created = 0;
    qint64 confirmed = -1;
    QPixmap thumbnail;
    bool failed = false;
    QString error;
    bool waiting = false;
    bool unavailable = false;

    file_transfer upload_transfer() const;
};

class outgoing_queue final : public QObject
{
    Q_OBJECT

   public:
    explicit outgoing_queue(QObject* parent = nullptr);

    QList<outgoing_item> const& items() const { return items_; }
    outgoing_item const* find(qint64 client_id) const;
    bool sending() const;
    void clear() { items_.clear(); }

    outgoing_item& add(outgoing_item item);
    void set_text(qint64 conversation,
                  qint64 client_id,
                  QString text,
                  quoted_message_data quote,
                  qint64 reply,
                  qint64 created,
                  bool sending,
                  QString rejection,
                  bool unavailable,
                  chat::text_options options);
    void discard_text(qint64 client_id);
    void keep_texts(QList<qint64> const& client_ids);
    void restore_attachment(
        qint64 conversation, qint64 id, QString path, QString caption, qint64 size, qint64 reply, qint64 confirmed, std::optional<voice_data> voice);
    void progress(qint64 id, qint64 bytes);
    void cancel(qint64 id);
    void fail(qint64 conversation, qint64 client_id, QString const& error);
    void settle(message_data const& message, qint64 self_user);
    bool resume(qint64 id);
    void interrupt_conversation(qint64 conversation, bool notify);
    void discard_replies(qint64 conversation, qint64 floor);
    void pause();
    bool apply_rooms(QList<conversation_data> const& rooms);

   signals:
    void changed(qint64 conversation);
    void interrupt_requested(qint64 client_id, bool cancel, QString path);

   private:
    outgoing_item* find_mutable(qint64 client_id);

    QList<outgoing_item> items_;
};

#endif
