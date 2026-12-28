#ifndef CHAT_QT_SRC_SIDEBAR_SEARCH_HPP
#define CHAT_QT_SRC_SIDEBAR_SEARCH_HPP

#include <QWidget>
#include <QTimer>

class avatar_cache;
class empty_state;
class QLabel;
class client_bridge;
class chat_widget;
class conversation_model;
struct message_data;
class user_model;
class QLineEdit;
class QListWidget;
class QListWidgetItem;

class sidebar_search final : public QWidget
{
    Q_OBJECT
   public:
    sidebar_search(client_bridge& client,
                   chat_widget const& chat,
                   QLineEdit& input,
                   user_model const& contacts,
                   conversation_model& rooms,
                   avatar_cache& avatars,
                   QWidget* parent);
    void search_in(qint64 conversation, QString const& title);
    void clear_scope();
    bool active() const;

   signals:
    void contact_requested(qint64 user, QString username);
    void room_requested(qint64 conversation);
    void message_requested(qint64 conversation, qint64 message);
    void active_changed();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    void activate(QListWidgetItem* row);
    void step(int direction);
    QListWidgetItem* first_result() const;
    void refresh_directory();
    void restart();
    void search(qint64 before);
    void load_more();
    void update_hit(qint64 conversation, message_data const& message);
    void drop_hits(qint64 conversation, qint64 through);
    void drop_orphan_heading();
    void refresh_status();
    client_bridge& client_;
    chat_widget const& chat_;
    QLineEdit& input_;
    user_model const& contacts_;
    conversation_model& rooms_;
    avatar_cache& avatars_;
    QWidget* scope_bar_;
    QLabel* scope_label_;
    QListWidget* results_;
    empty_state* empty_;
    QLabel* status_;
    QString error_;
    QTimer debounce_;
    quint64 request_ = 0;
    qint64 next_before_ = 0;
    qint64 scope_ = 0;
};
#endif
