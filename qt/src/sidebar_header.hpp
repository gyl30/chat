#ifndef CHAT_QT_SRC_SIDEBAR_HEADER_HPP
#define CHAT_QT_SRC_SIDEBAR_HEADER_HPP

#include <QFrame>
#include <QList>
#include <QPixmap>
#include <QString>

class QAction;
class QLabel;
class QLineEdit;
class QMenu;
class QToolButton;

class sidebar_header final : public QFrame
{
    Q_OBJECT

   public:
    explicit sidebar_header(QWidget* parent);

    QLineEdit& search() const { return *search_; }
    QList<QMenu*> menus() const;
    void set_account(QString const& username, QPixmap const& avatar, bool signed_in);
    void set_pending(quint64 unread, qint64 friend_requests, qint64 join_requests);
    void set_online(bool online);
    void refresh_theme();

   signals:
    void contacts_requested();
    void groups_requested();
    void profile_requested();
    void settings_requested();
    void create_group_requested();
    void add_friend_requested();
    void join_group_requested();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    QToolButton* menu_button_ = nullptr;
    QToolButton* add_button_ = nullptr;
    QLabel* badge_ = nullptr;
    QLineEdit* search_ = nullptr;
    QAction* contacts_ = nullptr;
    QAction* groups_ = nullptr;
    QAction* profile_ = nullptr;
    QAction* settings_ = nullptr;
    QAction* create_group_ = nullptr;
    QAction* add_friend_ = nullptr;
    QAction* join_group_ = nullptr;
};

#endif
