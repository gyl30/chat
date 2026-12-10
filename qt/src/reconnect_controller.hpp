#ifndef CHAT_QT_SRC_RECONNECT_CONTROLLER_HPP
#define CHAT_QT_SRC_RECONNECT_CONTROLLER_HPP

#include <functional>

#include <QObject>
#include <QString>

class QTimer;

class reconnect_controller final : public QObject
{
    Q_OBJECT

   public:
    reconnect_controller(std::function<bool()> connected, QObject* parent);

    bool active() const { return active_; }
    bool notice_visible() const { return notice_visible_; }

    void begin();
    void retry_now();
    void schedule();
    void finish();
    void stop();

   signals:
    void attempt_requested();
    void waiting();
    void status_changed(QString text, bool retry_enabled);

   private:
    bool scheduled() const;
    void announce_countdown();

    std::function<bool()> connected_;
    QTimer* retry_timer_;
    QTimer* countdown_timer_;
    QTimer* notice_timer_;
    QTimer* recovered_timer_;
    bool active_ = false;
    bool notice_visible_ = false;
    int attempt_ = 0;
    int seconds_left_ = 0;
};

#endif
