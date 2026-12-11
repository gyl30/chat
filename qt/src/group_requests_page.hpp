#ifndef CHAT_QT_SRC_GROUP_REQUESTS_PAGE_HPP
#define CHAT_QT_SRC_GROUP_REQUESTS_PAGE_HPP

#include <QWidget>

#include "user_data.hpp"

class avatar_cache;
class QLabel;
class QListWidget;
class QPushButton;

class group_requests_page final : public QWidget
{
    Q_OBJECT

   public:
    group_requests_page(avatar_cache* avatars, QWidget* parent);
    qint64 count() const;
    bool has_more() const { return next_ > 0; }
    void begin_refresh();
    void show_requests(QList<user_data> const& users, qint64 next, bool older);
    void show_load_error();
    void clear();
    void apply_permissions(bool can_manage, bool enabled);

   signals:
    void user_requested(qint64 user, QString username);
    void response_requested(qint64 user, bool accept);
    void more_requested(qint64 before);
    void selection_changed();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    qint64 current_user() const;

    avatar_cache* avatars_;
    QLabel* status_;
    QListWidget* list_;
    QPushButton* accept_;
    QPushButton* reject_;
    QPushButton* more_;
    qint64 next_ = 0;
};

#endif
