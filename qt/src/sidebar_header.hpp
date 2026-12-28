#ifndef CHAT_QT_SRC_SIDEBAR_HEADER_HPP
#define CHAT_QT_SRC_SIDEBAR_HEADER_HPP

#include <QFrame>
#include <QList>
#include <QPixmap>
#include <QString>

class QAction;
class QLineEdit;
class QMenu;
class QToolButton;

class sidebar_header final : public QFrame
{
    Q_OBJECT

   public:
    explicit sidebar_header(QWidget* parent);

    QLineEdit& search() const { return *search_; }
    QMenu* add_menu() const;
    void set_online(bool online);
    void refresh_theme();

   signals:
    void menu_requested();
    void create_group_requested();
    void add_friend_requested();
    void join_group_requested();
    void channels_requested();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    QToolButton* menu_button_ = nullptr;
    QToolButton* add_button_ = nullptr;
    QLineEdit* search_ = nullptr;
    QAction* create_group_ = nullptr;
    QAction* add_friend_ = nullptr;
    QAction* channels_ = nullptr;
    QAction* join_group_ = nullptr;
};

#endif
