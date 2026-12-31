#ifndef CHAT_QT_SRC_MESSAGE_CLIPBOARD_HPP
#define CHAT_QT_SRC_MESSAGE_CLIPBOARD_HPP

#include <QList>
#include <QPersistentModelIndex>
#include <QObject>

class QAbstractScrollArea;
class QPainter;
class QTimer;
class message_markdown;
struct message_code;
class toast;

class message_clipboard final : public QObject
{
   public:
    explicit message_clipboard(QAbstractScrollArea& view) : view_(view) {}
    void copy(message_code const& code, toast& feedback, QModelIndex const& index = {});
    void paint(QPainter& painter, message_markdown const& doc, QModelIndex const& index = {}) const;

   private:
    struct confirmation
    {
        QPersistentModelIndex index;
        int frame;
        QTimer* timer;
    };
    QAbstractScrollArea& view_;
    QList<confirmation> active_;
};

#endif
