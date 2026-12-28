#ifndef CHAT_QT_SRC_DESKTOP_NOTIFIER_HPP
#define CHAT_QT_SRC_DESKTOP_NOTIFIER_HPP

#include <functional>

#include <QHash>
#include <QObject>
#include <QString>

class QDBusMessage;
class QSystemTrayIcon;

class desktop_notifier final : public QObject
{
    Q_OBJECT

   public:
    desktop_notifier(QSystemTrayIcon& fallback, std::function<bool()> deliverable, QObject* parent);

    void show(QString const& title, QString const& summary);
    void clear();

   signals:
    void activated(QString token);

   private slots:
#if defined(CHAT_HAVE_DBUS)
    void activation_token(uint id, QString const& token, QDBusMessage const& message);
    void action_invoked(uint id, QString const& action, QDBusMessage const& message);
    void closed(uint id, uint reason, QDBusMessage const& message);
#endif

   private:
    QSystemTrayIcon& fallback_;
    std::function<bool()> deliverable_;
#if defined(CHAT_HAVE_DBUS)
    QHash<uint, QString> tokens_;
    QString owner_;
#endif
};

#endif
