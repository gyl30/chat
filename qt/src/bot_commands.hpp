#ifndef CHAT_QT_SRC_BOT_COMMANDS_HPP
#define CHAT_QT_SRC_BOT_COMMANDS_HPP

#include <QWidget>

class QPushButton;

class bot_commands final : public QWidget
{
    Q_OBJECT
   public:
    explicit bot_commands(QWidget& parent);
    void suggest(QString const& draft, bool direct, bool replying, QStringList const& aliases);
    bool complete();

   private:
    void insert(QString const& command);
    QList<QPushButton*> buttons_;
    QPushButton* only_ = nullptr;
    QString prefix_;

   signals:
    void completed(QString text);
};

#endif
