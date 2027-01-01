#include "reading_navigator.hpp"

#include <algorithm>
#include <utility>

#include <QApplication>
#include <QEvent>
#include <QMenu>
#include <QPushButton>
#include <QScopedValueRollback>
#include <QScrollBar>
#include <QTimer>
#include <QWheelEvent>

#include "conversation_model.hpp"
#include "diagnostic_log.hpp"
#include "icons.hpp"
#include "message_list_view.hpp"
#include "message_model.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

reading_navigator::reading_navigator(message_list_view& view,
                                     message_model& messages,
                                     conversation_model const& rooms,
                                     std::function<qint64(qint64)> history_floor,
                                     std::function<bool()> suspended,
                                     QWidget* parent)
    : QObject(parent), view_(view), messages_(messages), rooms_(rooms), history_floor_(std::move(history_floor)), suspended_(std::move(suspended))
{
    down_ = new QPushButton(view_.viewport());
    down_->setObjectName(QStringLiteral("historyDownButton"));
    down_->setIconSize(chat_theme::metrics().icon.action_size());
    down_->setAutoDefault(false);
    down_->hide();
    refresh_theme();
    connect(down_, &QPushButton::clicked, this, &reading_navigator::navigate_down);
    connect(view_.verticalScrollBar(), &QScrollBar::rangeChanged, this, &reading_navigator::update);
    connect(view_.verticalScrollBar(), &QScrollBar::valueChanged, this, &reading_navigator::on_scrolled);
    view_.viewport()->installEventFilter(this);
    view_.preserve_layout_ = [this](std::function<void()> const& change) { preserve(change); };
}

void reading_navigator::refresh_theme() { down_->setIcon(svg_icon(u"chevron-down", themed("text"), QSize(20, 20))); }

bool reading_navigator::eventFilter(QObject* object, QEvent* event)
{
    if (object == view_.viewport())
    {
        if (event->type() == QEvent::Wheel && ready() && wheel(*static_cast<QWheelEvent*>(event)))
        {
            return true;
        }
        if (event->type() == QEvent::Resize || event->type() == QEvent::Show)
        {
            update();
            QTimer::singleShot(0, &view_, [this] { mark_visible(); });
        }
    }
    else if (event->type() == QEvent::Hide)
    {
        QTimer::singleShot(0, this, &reading_navigator::mark_visible);
    }
    return QObject::eventFilter(object, event);
}

bool reading_navigator::wheel(QWheelEvent const& event)
{
    auto const* scroll = view_.verticalScrollBar();
    if (!exhausted_ && scroll->value() == scroll->minimum() && (event.pixelDelta().y() > 0 || event.angleDelta().y() > 0))
    {
        request_older();
        return true;
    }
    if (!tail_loaded_ && scroll->value() == scroll->maximum() && (event.pixelDelta().y() < 0 || event.angleDelta().y() < 0))
    {
        request_newer();
        return true;
    }
    return false;
}

void reading_navigator::on_scrolled(int value)
{
    const int previous = std::exchange(last_scroll_, value);
    if (changing_layout_)
    {
        return;
    }
    emit scrolled();
    update();
    mark_visible();
    const int threshold = view_.viewport()->height();
    if (value <= threshold && value < previous)
    {
        request_older();
    }
    else if (view_.verticalScrollBar()->maximum() - value <= threshold && value > previous)
    {
        request_newer();
    }
}

void reading_navigator::reset(qint64 self_user)
{
    self_user_ = self_user;
    positions_.clear();
    leave();
}

void reading_navigator::enter(qint64 conversation)
{
    if (conversation_ && loaded_)
    {
        auto where = capture(true);
        if (where.message)
        {
            positions_.insert(conversation_, where);
        }
        else
        {
            positions_.remove(conversation_);
        }
    }
    target_.reset();
    settled_scroll_.reset();
    returns_.clear();
    conversation_ = conversation;
    observed_tail_ = requested_read_ = 0;
    loaded_ = false;
    tail_loaded_ = false;
    exhausted_ = false;
    update();
}

void reading_navigator::leave()
{
    conversation_ = 0;
    target_.reset();
    settled_scroll_.reset();
    returns_.clear();
    observed_tail_ = requested_read_ = 0;
    tail_loaded_ = false;
    loaded_ = false;
    exhausted_ = false;
    set_loading(false);
    update();
}

void reading_navigator::connection_lost()
{
    auto const* scroll = view_.verticalScrollBar();
    if (auto const settled = std::exchange(settled_scroll_, std::nullopt); settled && *settled != scroll->value())
    {
        target_.reset();
    }
    if (!target_ && loaded_ && tail_loaded_ && scroll->value() == scroll->maximum())
    {
        target_ = target{history_page::kLatest};
    }
}

void reading_navigator::set_connection_available(bool available)
{
    connection_available_ = available;
    set_loading(available && conversation_ > 0);
    if (!available)
    {
        requested_read_ = 0;
    }
    update();
}

void reading_navigator::set_loading(bool loading)
{
    loading_ = loading;
    if (loading)
    {
        messages_.begin_page();
    }
    else
    {
        messages_.end_page();
    }
    emit loading_changed(loading && !loaded_);
}

reading_navigator::position reading_navigator::capture(bool live_anchor) const
{
    auto* bar = view_.verticalScrollBar();
    if (tail_loaded_ && bar->value() == bar->maximum())
    {
        return {};
    }
    auto top = view_.indexAt({1, 0});
    if (live_anchor && top.data(message_model::kDeletedRole).toBool())
    {
        for (int distance = 1; distance < messages_.rowCount(); ++distance)
        {
            for (int row : {top.row() + distance, top.row() - distance})
            {
                auto candidate = messages_.index(row, 0);
                if (candidate.data(message_model::kIdRole).toLongLong() && !candidate.data(message_model::kDeletedRole).toBool())
                {
                    return {candidate.data(message_model::kIdRole).toLongLong(), view_.visualRect(candidate).top()};
                }
            }
        }
        return {};
    }
    const auto id = top.data(message_model::kIdRole).toLongLong();
    return {id, view_.visualRect(top).top(), id ? 0 : top.data(message_model::kClientIdRole).toLongLong()};
}

void reading_navigator::restore(position where)
{
    if (!where.message && !where.client_id)
    {
        if (tail_loaded_)
        {
            view_.scrollToBottom();
        }
        return;
    }
    auto top = where.client_id ? messages_.outgoing_index(where.client_id) : messages_.message_index(where.message);
    if (top.isValid())
    {
        auto* scroll = view_.verticalScrollBar();
        if (where.offset)
        {
            scroll->setValue(scroll->value() + view_.visualRect(top).top() - *where.offset);
        }
        else
        {
            view_.setCurrentIndex(top);
            view_.scrollTo(top, QAbstractItemView::PositionAtCenter);
            view_.show_location(top);
        }
    }
}

void reading_navigator::preserve(std::function<void()> const& change)
{
    if (changing_layout_ || !loaded_)
    {
        change();
        return;
    }
    {
        QScopedValueRollback guard(changing_layout_, true);
        auto where = capture();
        const auto top = view_.indexAt({1, 0});
        const QPersistentModelIndex next = where.client_id ? top.siblingAtRow(top.row() + 1) : QModelIndex{};
        change();
        view_.doItemsLayout();
        if (where.client_id && next.isValid() && !messages_.outgoing_index(where.client_id).isValid())
        {
            where.client_id = next.data(message_model::kClientIdRole).toLongLong();
        }
        restore(where);
    }
    mark_visible();
    update();
}

bool reading_navigator::viewing_latest() const
{
    auto const* scroll = view_.verticalScrollBar();
    return reading_enabled() && tail_loaded_ && scroll->value() == scroll->maximum();
}

bool reading_navigator::reading_enabled() const
{
    return !suspended_() && connection_available_ && ready() && view_.isVisible() && view_.window()->isActiveWindow() &&
           !view_.window()->isMinimized() && !QApplication::activeModalWidget() && !QApplication::activePopupWidget();
}

void reading_navigator::request(target next)
{
    target_ = next;
    settled_scroll_.reset();
    if (connection_available_ || !loaded_)
    {
        set_loading(true);
        update();
        emit history_requested(conversation_, next.page, next.where.message);
    }
}

void reading_navigator::request_position(position where) { request({history_page::kAround, where}); }

void reading_navigator::request_entry_history()
{
    auto where = positions_.take(conversation_);
    if (where.message > history_floor_(conversation_))
    {
        request_position(where);
        return;
    }
    request({history_page::kUnread});
}

void reading_navigator::begin_refresh()
{
    const auto* scroll = view_.verticalScrollBar();
    const bool at_end = loaded_ && tail_loaded_ && scroll->value() == scroll->maximum();
    tail_loaded_ = false;
    if (target_)
    {
        if (target_->page == history_page::kAround && target_->where.message <= history_floor_(conversation_))
        {
            request_entry_history();
        }
        else
        {
            request(*target_);
        }
        return;
    }
    if (!loaded_)
    {
        request_entry_history();
        return;
    }
    if (at_end)
    {
        request({history_page::kLatest});
        return;
    }
    set_loading(true);
    update();
    emit history_requested(conversation_, history_page::kRefresh, std::max<qint64>(0, messages_.first_message_id() - 1));
}

void reading_navigator::reload()
{
    if (conversation_ <= 0 || !connection_available_)
    {
        return;
    }
    returns_.clear();
    observed_tail_ = 0;
    messages_.discard_stored_rows();
    request({history_page::kUnread});
}

void reading_navigator::update()
{
    auto* viewport = view_.viewport();
    auto const* scroll = view_.verticalScrollBar();
    const auto pending = unread();
    const bool returning = !returns_.isEmpty();
    const auto gap = scroll->maximum() - scroll->value();
    const bool away = returning || !tail_loaded_ || gap > (pending ? 0 : viewport->height() / 2);
    down_->setText(!returning && pending ? QString::number(pending) : QString{});
    down_->setToolTip(returning ? QStringLiteral("返回上次阅读位置") : pending ? QStringLiteral("前往未读消息") : QStringLiteral("返回最新消息"));
    down_->setAccessibleName(down_->toolTip());
    down_->adjustSize();
    auto const inset = chat_theme::metrics().chat.navigator_inset;
    down_->move(viewport->width() - down_->width() - inset, viewport->height() - down_->height() - inset);
    down_->setVisible(conversation_ > 0 && loaded_ && away);
    down_->setEnabled(connection_available_ && !loading_);
}

quint64 reading_navigator::unread() const
{
    auto const& rooms = rooms_.items();
    auto room = std::ranges::find(rooms, conversation_, &conversation_data::id);
    return room != rooms.end() ? room->unread : 0;
}

qint64 reading_navigator::effective_read_position() const { return std::max(requested_read_, messages_.read_position(self_user_)); }

void reading_navigator::scroll_to_unread(QModelIndex const& index)
{
    auto* scroll = view_.verticalScrollBar();
    if (tail_loaded_ && view_.visualRect(index).top() >= scroll->maximum() - scroll->value())
    {
        messages_.set_unread_boundary(0);
        view_.scrollToBottom();
        return;
    }
    messages_.set_unread_boundary(index.data(message_model::kIdRole).toLongLong());
    view_.doItemsLayout();
    scroll->setValue(scroll->value() + view_.visualRect(index).top() - std::min(64, view_.viewport()->height() / 5));
}

void reading_navigator::jump_to(qint64 id)
{
    if (id <= history_floor_(conversation_))
    {
        return;
    }
    const auto found = messages_.message_index(id);
    if (found.data(message_model::kDeletedRole).toBool())
    {
        return;
    }
    if (!found.isValid() && !connection_available_)
    {
        emit status(QStringLiteral("重新连接后可以查看这条消息"));
        return;
    }
    returns_.push_back(capture());
    if (found.isValid() && !target_)
    {
        restore({id, std::nullopt});
    }
    else
    {
        request_position({id, std::nullopt});
    }
    update();
}

void reading_navigator::navigate_down()
{
    if (!returns_.isEmpty())
    {
        const auto origin = returns_.takeLast();
        if (origin.client_id && messages_.outgoing_index(origin.client_id).isValid())
        {
            restore(origin);
        }
        else if (!origin.message)
        {
            return_to_latest();
        }
        else if (!target_ && messages_.message_index(origin.message).isValid())
        {
            restore(origin);
        }
        else
        {
            request_position(origin);
        }
        update();
        return;
    }
    auto const read = effective_read_position();
    auto const next = messages_.next_incoming(read);
    if (next.isValid() && view_.visualRect(next).top() < view_.viewport()->height())
    {
        return_to_latest();
    }
    else if ((!exhausted_ && read < messages_.first_message_id()) || (!next.isValid() && !tail_loaded_))
    {
        request({history_page::kUnread});
        preserve([&] { messages_.set_unread_boundary(0); });
    }
    else if (next.isValid())
    {
        scroll_to_unread(next);
        mark_visible();
    }
    else
    {
        return_to_latest();
    }
}

void reading_navigator::request_older()
{
    if (conversation_ <= 0 || !loaded_ || loading_ || exhausted_)
    {
        return;
    }
    auto const before = messages_.first_message_id();
    if (before <= 0)
    {
        exhausted_ = true;
        return;
    }
    set_loading(true);
    emit history_requested(conversation_, history_page::kOlder, before);
}

void reading_navigator::request_newer()
{
    if (connection_available_ && ready() && !tail_loaded_)
    {
        set_loading(true);
        emit history_requested(conversation_, history_page::kNewer, std::max(messages_.last_message_id(), history_floor_(conversation_)));
    }
}

void reading_navigator::return_to_latest()
{
    returns_.clear();
    if (tail_loaded_ && !loading_ && connection_available_)
    {
        target_.reset();
        {
            QScopedValueRollback guard(changing_layout_, true);
            messages_.set_unread_boundary(0);
            view_.doItemsLayout();
            view_.scrollToBottom();
        }
        mark_visible();
        update();
    }
    else
    {
        request({history_page::kLatest});
        preserve([&] { messages_.set_unread_boundary(0); });
    }
}

void reading_navigator::apply_page(page_info const& page, merge_page const& merge)
{
    auto const settled = std::exchange(settled_scroll_, std::nullopt);
    if (!settled && page.kind == history_page::kUnread && loaded_ && page.first_unread && *page.first_unread > effective_read_position() &&
        *page.first_unread < messages_.first_message_id())
    {
        set_loading(false);
        return_to_latest();
        return;
    }
    const bool position_page = page.kind == history_page::kLatest || page.kind == history_page::kUnread || page.kind == history_page::kAround;
    const auto previous = capture();
    const auto previous_first = messages_.first_message_id();
    const auto previous_tail = messages_.last_message_id();
    const auto wanted = target_;
    bool keep = settled && (page.kind == history_page::kAround || *settled != view_.verticalScrollBar()->value());
    {
        QScopedValueRollback guard(changing_layout_, true);
        const auto extent = merge(previous_first, previous_tail);
        keep = keep && !extent.replaced;
        chat::diagnostics::log("layer=qt event=history_applied user={} conversation={} page={} first={} last={} older={} newer={}",
                               self_user_,
                               conversation_,
                               static_cast<int>(page.kind),
                               extent.first,
                               extent.last,
                               page.has_more,
                               page.has_newer);
        if (page.kind == history_page::kOlder || (position_page && (extent.replaced || !previous_first || extent.first <= previous_first)))
        {
            exhausted_ = !page.has_more;
        }
        if (page.kind != history_page::kOlder && (extent.replaced || !page.has_newer || extent.last >= previous_tail))
        {
            tail_loaded_ = !page.has_newer && observed_tail_ <= messages_.last_message_id();
        }
        emit page_merged();
    }
    QModelIndex anchor;
    if (!keep && page.kind == history_page::kUnread && page.first_unread)
    {
        anchor = messages_.next_incoming(std::max(*page.first_unread - 1, effective_read_position()));
        if (!anchor.isValid() && !tail_loaded_ && !page.refreshing)
        {
            messages_.discard_stored_rows();
            request({history_page::kUnread});
            return;
        }
    }
    if (!keep && position_page && !anchor.isValid())
    {
        messages_.set_unread_boundary(0);
    }
    view_.doItemsLayout();
    if (keep)
    {
        restore(previous);
        target_.reset();
    }
    else if (anchor.isValid())
    {
        scroll_to_unread(anchor);
    }
    else if (page.kind == history_page::kAround && target_)
    {
        auto where = std::exchange(target_, std::nullopt)->where;
        auto index = messages_.message_index(where.message);
        if (index.isValid() && (where.offset || !index.data(message_model::kDeletedRole).toBool()))
        {
            restore(where);
        }
        else
        {
            request_entry_history();
            return;
        }
    }
    else if (position_page || (target_ && target_->page == history_page::kLatest))
    {
        view_.scrollToBottom();
    }
    else
    {
        restore(previous);
    }
    if (target_ && (target_->page == history_page::kUnread || (target_->page == history_page::kLatest && tail_loaded_)))
    {
        target_.reset();
    }
    loaded_ = true;
    emit status({});
    if (page.refreshing)
    {
        target_ = wanted;
        settled_scroll_ = view_.verticalScrollBar()->value();
        set_loading(true);
        update();
        return;
    }
    if (page.kind == history_page::kRefresh && page.has_more && page.end > 0 && page.end < previous_tail)
    {
        set_loading(true);
        emit history_requested(conversation_, history_page::kRefresh, page.end);
        return;
    }
    set_loading(false);
    if (!tail_loaded_ && ((target_ && target_->page == history_page::kLatest) || !messages_.last_message_id() ||
                          (page.kind != history_page::kOlder && !page.has_newer && observed_tail_ > page.end)))
    {
        request_newer();
    }
    update();
    mark_visible();
}

void reading_navigator::history_failed()
{
    settled_scroll_.reset();
    set_loading(false);
    update();
    const auto failed = std::exchange(target_, std::nullopt);
    if (failed && failed->page == history_page::kAround && !loaded_)
    {
        request_entry_history();
    }
}

void reading_navigator::message_deleted(qint64 id)
{
    returns_.removeIf([&](position const& where) { return where.message == id; });
    if (id == messages_.unread_boundary())
    {
        messages_.set_unread_boundary(messages_.next_incoming(id).data(message_model::kIdRole).toLongLong());
        update();
    }
}

void reading_navigator::forget_through(qint64 conversation, qint64 floor)
{
    if (positions_.value(conversation).message <= floor)
    {
        positions_.remove(conversation);
    }
}

void reading_navigator::discard_through(qint64 floor)
{
    returns_.removeIf([floor](position const& where) { return where.message && where.message <= floor; });
    preserve(
        [&]
        {
            if (messages_.first_message_id() > 0 && messages_.first_message_id() <= floor)
            {
                exhausted_ = true;
            }
            messages_.discard_through(floor);
            if (messages_.unread_boundary() <= floor)
            {
                messages_.set_unread_boundary(0);
            }
        });
    if (observed_tail_ <= floor)
    {
        observed_tail_ = 0;
    }
    if (!messages_.last_message_id())
    {
        request_newer();
    }
    update();
}

void reading_navigator::resume_after_menu(QMenu& menu)
{
    connect(&menu, &QMenu::aboutToHide, this, [this] { QTimer::singleShot(0, this, &reading_navigator::mark_visible); });
}

void reading_navigator::mark_visible()
{
    if (changing_layout_ || !reading_enabled())
    {
        return;
    }
    auto const height = view_.viewport()->height();
    auto bottom = view_.indexAt(QPoint(1, height - 1));
    auto const floor = effective_read_position();
    for (int row = bottom.isValid() ? bottom.row() : messages_.rowCount() - 1; row >= 0; --row)
    {
        auto index = messages_.index(row, 0);
        auto rect = view_.visualRect(index);
        if (rect.bottom() < 0)
        {
            break;
        }
        auto const id = index.data(message_model::kIdRole).toLongLong();
        if (id > 0 && id <= floor)
        {
            break;
        }
        if (id > floor && rect.bottom() < height && !index.data(message_model::kOutgoingRole).toBool() &&
            !index.data(message_model::kDeletedRole).toBool())
        {
            requested_read_ = id;
            emit read_requested(conversation_, id);
            break;
        }
    }
}

void reading_navigator::read_failed() { requested_read_ = 0; }
