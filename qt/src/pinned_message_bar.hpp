#ifndef CHAT_QT_SRC_PINNED_MESSAGE_BAR_HPP
#define CHAT_QT_SRC_PINNED_MESSAGE_BAR_HPP

#include <QWidget>

class QPushButton;
class QToolButton;

class pinned_message_bar final : public QWidget
{
    Q_OBJECT

   public:
    explicit pinned_message_bar(QWidget* parent);

    void show_pinned(QString const& summary, bool can_unpin, bool enabled);
    void hide_pinned(bool enabled);

   signals:
    void jump_requested();
    void unpin_requested();

   private:
    QPushButton* message_ = nullptr;
    QToolButton* unpin_ = nullptr;
};

#endif
