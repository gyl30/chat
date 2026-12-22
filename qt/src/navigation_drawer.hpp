#ifndef CHAT_QT_SRC_NAVIGATION_DRAWER_HPP
#define CHAT_QT_SRC_NAVIGATION_DRAWER_HPP

#include <QList>
#include <QPixmap>
#include <QString>
#include <QWidget>
#include <utility>

class QAbstractButton;
class QFrame;
class QHBoxLayout;
class QLabel;
class QPushButton;
class QVariantAnimation;

class navigation_drawer final : public QWidget
{
    Q_OBJECT

   public:
    navigation_drawer(QWidget& host, QWidget const& covered);

    void open();
    void close();
    bool is_open() const { return open_; }
    void set_account(qint64 user, QString const& name, QString const& username, QPixmap const& avatar);
    void set_online(bool online);
    void refresh_theme();

   signals:
    void account_requested();
    void contacts_requested();
    void groups_requested();
    void bookmarks_requested();
    void settings_requested();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;
    void mousePressEvent(QMouseEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;
    void paintEvent(QPaintEvent* event) override;
    bool focusNextPrevChild(bool next) override;

   private:
    QWidget const& covered_;
    QPushButton* add_item(QString const& text, QString const& name, QString const& icon, void (navigation_drawer::*signal)());
    void choose(void (navigation_drawer::*signal)());
    void layout_sheet();
    void refresh_avatar();

    QFrame* sheet_ = nullptr;
    QPushButton* account_ = nullptr;
    QLabel* avatar_ = nullptr;
    QHBoxLayout* identity_ = nullptr;
    QLabel* name_ = nullptr;
    QLabel* username_ = nullptr;
    QList<std::pair<QLabel*, QString>> items_;
    QPushButton* bookmarks_ = nullptr;
    QAbstractButton* night_ = nullptr;
    QLabel* night_icon_ = nullptr;
    QVariantAnimation* animation_ = nullptr;
    qint64 user_ = 0;
    QString display_name_;
    QPixmap avatar_image_;
    qreal progress_ = 0;
    bool open_ = false;
};

#endif
