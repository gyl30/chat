#ifndef CHAT_QT_SRC_VOICE_RECORD_BAR_HPP
#define CHAT_QT_SRC_VOICE_RECORD_BAR_HPP

#include <QFrame>
#include <QIcon>

class QLabel;
class QToolButton;

class voice_record_bar final : public QFrame
{
    Q_OBJECT

   public:
    explicit voice_record_bar(QIcon const& send_icon, QWidget* parent = nullptr);

    void set_elapsed(qint64 duration_ms);
    void refresh_theme(QIcon const& send_icon);

   signals:
    void cancel_requested();
    void send_requested();

   private:
    QLabel* time_ = nullptr;
    QToolButton* cancel_ = nullptr;
    QToolButton* send_ = nullptr;
};

#endif
