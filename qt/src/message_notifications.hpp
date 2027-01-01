#ifndef CHAT_QT_SRC_MESSAGE_NOTIFICATIONS_HPP
#define CHAT_QT_SRC_MESSAGE_NOTIFICATIONS_HPP

#include <functional>
#include <utility>

#include <QList>

#include "message_data.hpp"

class chat_widget;
class desktop_notifier;

class message_notifications
{
   public:
    message_notifications(chat_widget& chat, desktop_notifier& notifier, std::function<bool()> live, std::function<bool(qint64)> reading);

    bool enabled() const { return enabled_; }
    bool preview() const { return preview_; }
    void set_enabled(bool enabled);
    void set_preview(bool preview);

    void notify(message_data const& message);
    void retry_pending();
    void update(message_data const& message);
    void discard_through(qint64 conversation, qint64 through);
    void discard_conversation(qint64 conversation);
    void clear_pending();
    void clear();

   private:
    chat_widget& chat_;
    desktop_notifier& notifier_;
    std::function<bool()> live_;
    std::function<bool(qint64)> reading_;
    bool enabled_ = true;
    bool preview_ = true;
    QList<message_data> pending_;
    QList<std::pair<qint64, qint64>> streaming_;
};

#endif
