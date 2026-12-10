#ifndef CHAT_QT_SRC_CHAT_HEADER_HPP
#define CHAT_QT_SRC_CHAT_HEADER_HPP

#include <QFrame>

class QAction;
class QIcon;
class QLabel;
class QPushButton;

class chat_header final : public QFrame
{
    Q_OBJECT

   public:
    chat_header(QAction* search_action, QWidget* parent);

    void show_conversation(QString const& name, QIcon const& icon);
    void set_status(QString const& text);

   signals:
    void title_clicked();

   private:
    QPushButton* title_ = nullptr;
    QLabel* name_ = nullptr;
    QLabel* status_ = nullptr;
};

#endif
