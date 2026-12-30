#ifndef CHAT_QT_SRC_READING_NAVIGATOR_HPP
#define CHAT_QT_SRC_READING_NAVIGATOR_HPP

#include <QHash>
#include <QList>
#include <QModelIndex>
#include <QObject>
#include <functional>
#include <optional>

#include "message_data.hpp"

class QMenu;
class QPushButton;
class QWheelEvent;
class conversation_model;
class message_list_view;
class message_model;

class reading_navigator final : public QObject
{
    Q_OBJECT

   public:
    struct page_extent
    {
        qint64 first = 0;
        qint64 last = 0;
        bool replaced = false;
    };
    struct page_info
    {
        history_page kind;
        bool has_more;
        bool has_newer;
        std::optional<qint64> first_unread;
        qint64 end;
        bool refreshing;
    };
    using merge_page = std::function<page_extent(qint64 previous_first, qint64 previous_tail)>;

    reading_navigator(message_list_view& view,
                      message_model& messages,
                      conversation_model const& rooms,
                      std::function<qint64(qint64)> history_floor,
                      std::function<bool()> suspended,
                      QWidget* parent);

    QPushButton& button() const { return *down_; }
    bool loaded() const { return loaded_; }
    bool loading() const { return loading_; }
    bool tail_loaded() const { return tail_loaded_; }
    bool viewing_latest() const;
    qint64 effective_read_position() const;

    void reset(qint64 self_user);
    void enter(qint64 conversation);
    void leave();
    void set_connection_available(bool available);
    void connection_lost();
    void set_loading(bool loading);
    void refresh_theme();

    void update();
    void preserve(std::function<void()> const& change);
    void mark_visible();
    void resume_after_menu(QMenu& menu);

    void request_entry_history();
    void request_older();
    void request_newer();
    void begin_refresh();
    void reload();
    void return_to_latest();
    void jump_to(qint64 id);
    void apply_page(page_info const& page, merge_page const& merge);
    void history_failed();
    void read_failed();

    void observe_tail(qint64 id) { observed_tail_ = std::max(observed_tail_, id); }
    void message_deleted(qint64 id);
    void discard_through(qint64 floor);
    void forget(qint64 conversation) { positions_.remove(conversation); }
    void enter_at(qint64 conversation, qint64 message) { positions_.insert(conversation, {message, std::nullopt}); }
    void forget_through(qint64 conversation, qint64 floor);

   signals:
    void loading_changed(bool loading);
    void history_requested(qint64 conversation, history_page page, qint64 cursor);
    void read_requested(qint64 conversation, qint64 message);
    void scrolled();
    void page_merged();
    void status(QString message);

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;

   private:
    bool ready() const { return loaded_ && !loading_; }
    struct position
    {
        qint64 message = 0;
        std::optional<int> offset = 0;
        qint64 client_id = 0;
    };
    struct target
    {
        history_page page;
        position where{};
    };

    bool reading_enabled() const;
    quint64 unread() const;
    position capture(bool live_anchor = false) const;
    void restore(position where);
    void request(target next);
    void request_position(position where);
    void scroll_to_unread(QModelIndex const& index);
    void navigate_down();
    bool wheel(QWheelEvent const& event);
    void on_scrolled(int value);

    message_list_view& view_;
    message_model& messages_;
    conversation_model const& rooms_;
    std::function<qint64(qint64)> history_floor_;
    std::function<bool()> suspended_;
    QPushButton* down_ = nullptr;
    QHash<qint64, position> positions_;
    QList<position> returns_;
    std::optional<target> target_;
    qint64 conversation_ = 0;
    qint64 self_user_ = 0;
    qint64 observed_tail_ = 0;
    qint64 requested_read_ = 0;
    int last_scroll_ = 0;
    std::optional<int> settled_scroll_;
    bool loaded_ = false;
    bool loading_ = false;
    bool tail_loaded_ = false;
    bool exhausted_ = false;
    bool changing_layout_ = false;
    bool connection_available_ = true;
};

#endif
