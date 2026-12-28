#include "sidebar_search.hpp"

#include "avatar.hpp"
#include "empty_state.hpp"
#include "icons.hpp"
#include "message_preview.hpp"
#include "chat_widget.hpp"
#include "client_bridge.hpp"
#include "conversation_model.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "user_model.hpp"
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QScrollBar>
#include <QShortcut>
#include <QToolButton>
#include <QVBoxLayout>
#include <limits>

namespace
{
bool directory_item(QListWidgetItem const& row)
{
    return row.data(preview_role::kDirectory).isValid() || row.data(preview_role::kHeading).toInt() == 1;
}
}

sidebar_search::sidebar_search(client_bridge& client,
                               chat_widget const& chat,
                               QLineEdit& input,
                               user_model const& contacts,
                               conversation_model& rooms,
                               avatar_cache& avatars,
                               QWidget* parent)
    : QWidget(parent), client_(client), chat_(chat), input_(input), contacts_(contacts), rooms_(rooms), avatars_(avatars)
{
    setObjectName(QStringLiteral("sidebarSearchPanel"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().sidebar.search_margins);
    scope_bar_ = new QWidget(this);
    scope_bar_->setObjectName(QStringLiteral("sidebarSearchScope"));
    auto* scope_layout = new QHBoxLayout(scope_bar_);
    scope_layout->setContentsMargins(chat_theme::metrics().sidebar.search_scope_margins);
    scope_label_ = new QLabel(scope_bar_);
    scope_label_->setObjectName(QStringLiteral("sidebarSearchScopeLabel"));
    scope_label_->setTextFormat(Qt::PlainText);
    scope_layout->addWidget(scope_label_, 1);
    auto* leave_scope = new QToolButton(scope_bar_);
    leave_scope->setObjectName(QStringLiteral("sidebarSearchScopeClose"));
    leave_scope->setAccessibleName(QStringLiteral("退出会话内搜索"));
    leave_scope->setToolTip(QStringLiteral("退出会话内搜索"));
    leave_scope->setAutoRaise(true);
    leave_scope->setCursor(Qt::PointingHandCursor);
    auto recolor = [leave_scope] { leave_scope->setIcon(svg_icon(u"close", themed("text_secondary"), chat_theme::metrics().icon.action_size())); };
    recolor();
    connect(&theme_manager::instance(), &theme_manager::changed, leave_scope, recolor);
    connect(leave_scope, &QToolButton::clicked, this, &sidebar_search::clear_scope);
    scope_layout->addWidget(leave_scope);
    scope_bar_->hide();
    layout->addWidget(scope_bar_);
    results_ = new QListWidget(this);
    results_->setObjectName(QStringLiteral("sidebarSearchResults"));
    results_->setAccessibleName(QStringLiteral("好友、群聊和聊天记录搜索结果"));
    style_message_previews(*results_, input, &avatars_, true);
    layout->addWidget(results_, 1);
    empty_ = new empty_state(*results_->viewport(), QStringLiteral("sidebarSearchEmpty"));
    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("sidebarSearchStatus"));
    status_->setTextFormat(Qt::PlainText);
    status_->setWordWrap(true);
    status_->setAlignment(Qt::AlignCenter);
    status_->hide();
    layout->addWidget(status_);
    debounce_.setSingleShot(true);
    debounce_.setInterval(220);
    connect(&debounce_, &QTimer::timeout, this, [this] { search(0); });
    connect(&input_,
            &QLineEdit::textChanged,
            this,
            [this]
            {
                restart();
                refresh_directory();
                emit active_changed();
            });
    connect(&contacts_, &QAbstractItemModel::modelReset, this, &sidebar_search::refresh_directory);
    connect(&rooms_, &QAbstractItemModel::modelReset, this, &sidebar_search::refresh_directory);
    connect(&contacts_,
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const&, QModelIndex const&, QList<int> const& roles)
            {
                if (roles.isEmpty() || roles.contains(user_model::kSearchRole) || roles.contains(Qt::DisplayRole))
                {
                    refresh_directory();
                }
            });
    connect(&rooms_,
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const&, QModelIndex const&, QList<int> const& roles)
            {
                if (roles.isEmpty() || roles.contains(conversation_model::kUsernameRole) || roles.contains(Qt::DisplayRole))
                {
                    refresh_directory();
                }
            });
    connect(results_, &QListWidget::itemClicked, this, &sidebar_search::activate);
    connect(results_, &QListWidget::itemActivated, this, &sidebar_search::activate);
    connect(results_->verticalScrollBar(),
            &QScrollBar::valueChanged,
            this,
            [this](int value)
            {
                if (value > 0 && value == results_->verticalScrollBar()->maximum())
                {
                    load_more();
                }
            });
    for (auto const direction : {1, -1})
    {
        auto* shortcut = new QShortcut(direction > 0 ? QKeySequence(Qt::Key_F3) : QKeySequence(Qt::SHIFT | Qt::Key_F3), this);
        shortcut->setContext(Qt::WindowShortcut);
        connect(shortcut, &QShortcut::activated, this, [this, direction] { step(direction); });
    }
    input_.installEventFilter(this);
    connect(&client_,
            &client_bridge::global_search_received,
            this,
            [this](quint64 request, chat::message_search_page const& page, QString const& error)
            {
                if (request != request_)
                {
                    return;
                }
                request_ = 0;
                error_ = error;
                if (!error_.isEmpty())
                {
                    refresh_status();
                    return;
                }
                bool const first_page = !next_before_;
                next_before_ = page.next_before.value_or(0);
                if (first_page && !scope_ && !page.messages.empty())
                {
                    auto* heading = new QListWidgetItem(QStringLiteral("聊天记录"), results_);
                    heading->setData(preview_role::kHeading, 2);
                    heading->setFlags(Qt::NoItemFlags);
                }
                for (auto hit : page.messages)
                {
                    if (scope_)
                    {
                        hit.title.clear();
                    }
                    auto* row = new QListWidgetItem;
                    set_message_preview(*row, hit, QString::fromStdString(hit.snippet));
                    results_->addItem(row);
                }
                refresh_status();
                QTimer::singleShot(0,
                                   this,
                                   [this]
                                   {
                                       results_->doItemsLayout();
                                       if (results_->verticalScrollBar()->maximum() == 0)
                                       {
                                           load_more();
                                       }
                                   });
            });
    connect(&client_,
            &client_bridge::message_updated,
            this,
            [this](qint64 conversation, message_data const& message, QString const& error)
            {
                if (error.isEmpty())
                {
                    update_hit(conversation, message);
                }
            });
    connect(&client_,
            &client_bridge::personal_view_changed,
            this,
            [this](qint64 conversation, QString const& action, qint64 through)
            {
                if (action == "clear")
                {
                    drop_hits(conversation, through);
                }
            });
    connect(&client_,
            &client_bridge::conversation_changed,
            this,
            [this](qint64 conversation, bool removed)
            {
                if (!removed)
                {
                    return;
                }
                if (conversation == scope_)
                {
                    clear_scope();
                }
                else
                {
                    drop_hits(conversation, std::numeric_limits<qint64>::max());
                }
            });
    connect(&chat_, &chat_widget::connection_availability_changed, this, &sidebar_search::restart);
}

void sidebar_search::search_in(qint64 conversation, QString const& title)
{
    scope_ = conversation;
    scope_label_->setText(QStringLiteral("在「%1」中搜索").arg(title));
    scope_bar_->show();
    if (input_.text().isEmpty())
    {
        restart();
        refresh_directory();
        emit active_changed();
    }
    else
    {
        input_.clear();
    }
    input_.setFocus(Qt::ShortcutFocusReason);
}

void sidebar_search::clear_scope()
{
    if (!scope_)
    {
        return;
    }
    scope_ = 0;
    scope_bar_->hide();
    restart();
    refresh_directory();
    emit active_changed();
}

bool sidebar_search::active() const { return scope_ || !input_.text().trimmed().isEmpty(); }

void sidebar_search::activate(QListWidgetItem* row)
{
    auto const id = row->data(preview_role::kDirectory).toLongLong();
    auto const message = row->data(preview_role::kMessage).toLongLong();
    if (id < 0)
    {
        emit room_requested(-id);
    }
    else if (id > 0)
    {
        emit contact_requested(id, row->data(preview_role::kSender).toString());
    }
    else if (message)
    {
        results_->setCurrentItem(row);
        emit message_requested(row->data(preview_role::kConversation).toLongLong(), message);
    }
}

void sidebar_search::step(int direction)
{
    if (!isVisible())
    {
        return;
    }
    auto const count = results_->count();
    for (auto row = results_->currentRow() + direction; row >= 0 && row < count; row += direction)
    {
        auto* item = results_->item(row);
        if (item->data(preview_role::kMessage).toLongLong())
        {
            results_->scrollToItem(item);
            activate(item);
            return;
        }
    }
    if (direction > 0)
    {
        load_more();
    }
}

QListWidgetItem* sidebar_search::first_result() const
{
    for (int i = 0; i < results_->count(); ++i)
    {
        if (results_->item(i)->flags() & Qt::ItemIsEnabled)
        {
            return results_->item(i);
        }
    }
    return nullptr;
}

bool sidebar_search::eventFilter(QObject* object, QEvent* event)
{
    if (object != &input_ || event->type() != QEvent::KeyPress || !active())
    {
        return QWidget::eventFilter(object, event);
    }
    auto const key = static_cast<QKeyEvent*>(event)->key();
    if (key == Qt::Key_Escape)
    {
        if (input_.text().isEmpty())
        {
            clear_scope();
        }
        else
        {
            input_.clear();
        }
        return true;
    }
    auto* first = first_result();
    if (!first || (key != Qt::Key_Down && key != Qt::Key_Return && key != Qt::Key_Enter))
    {
        return QWidget::eventFilter(object, event);
    }
    if (key == Qt::Key_Down)
    {
        results_->setCurrentItem(first);
        results_->setFocus(Qt::TabFocusReason);
    }
    else
    {
        activate(first);
    }
    return true;
}

void sidebar_search::refresh_directory()
{
    while (results_->count() && directory_item(*results_->item(0)))
    {
        delete results_->takeItem(0);
    }
    int next = 0;
    auto query = input_.text().trimmed();
    if (query.isEmpty() || scope_)
    {
        refresh_status();
        return;
    }
    auto heading = [this, &next](QString const& text)
    {
        auto* item = new QListWidgetItem(text);
        item->setData(preview_role::kHeading, 1);
        item->setFlags(Qt::NoItemFlags);
        results_->insertItem(next++, item);
    };
    bool first = true;
    for (int row = 0; row < contacts_.rowCount(); ++row)
    {
        auto index = contacts_.index(row, 0);
        if (!index.data(user_model::kSearchRole).toString().contains(query, Qt::CaseInsensitive))
        {
            continue;
        }
        if (first)
        {
            heading(QStringLiteral("好友"));
            first = false;
        }
        auto const& user = *contacts_.user_at(index);
        auto* item = new QListWidgetItem(user.display_name());
        item->setData(preview_role::kDirectory, user.id);
        item->setData(preview_role::kSender, user.username);
        results_->insertItem(next++, item);
    }
    first = true;
    for (auto const& room : rooms_.items())
    {
        if (room.direct() || !room.username.contains(query, Qt::CaseInsensitive))
        {
            continue;
        }
        if (first)
        {
            heading(QStringLiteral("群聊和频道"));
            first = false;
        }
        auto* item = new QListWidgetItem(room.username);
        item->setData(preview_role::kDirectory, -room.id);
        results_->insertItem(next++, item);
    }
    refresh_status();
}

void sidebar_search::restart()
{
    request_ = 0;
    next_before_ = 0;
    error_.clear();
    debounce_.stop();
    while (results_->count() && !directory_item(*results_->item(results_->count() - 1)))
    {
        delete results_->takeItem(results_->count() - 1);
    }
    if (chat_.connection_available() && !input_.text().trimmed().isEmpty())
    {
        debounce_.start();
    }
    refresh_status();
}

void sidebar_search::search(qint64 before)
{
    chat::message_search_filter filter;
    filter.query = input_.text().toStdString();
    if (scope_)
    {
        filter.conversation = scope_;
    }
    request_ = client_.search_all_messages(filter, before);
    refresh_status();
}

void sidebar_search::load_more()
{
    if (!request_ && next_before_ && chat_.connection_available())
    {
        search(next_before_);
    }
}

void sidebar_search::update_hit(qint64 conversation, message_data const& message)
{
    if (request_)
    {
        restart();
        return;
    }
    auto const query = input_.text().trimmed();
    for (int i = 0; i < results_->count(); ++i)
    {
        auto* row = results_->item(i);
        if (row->data(preview_role::kMessage).toLongLong() != message.id || row->data(preview_role::kConversation).toLongLong() != conversation)
        {
            continue;
        }
        if (message.deleted || (!message.attachment && !message.text.contains(query, Qt::CaseInsensitive)))
        {
            delete results_->takeItem(i);
            drop_orphan_heading();
        }
        else if (!message.attachment)
        {
            set_preview_snippet(*row, matched_message_excerpt(message.text, query));
        }
        return;
    }
}

void sidebar_search::drop_hits(qint64 conversation, qint64 through)
{
    if (request_)
    {
        restart();
        return;
    }
    for (int i = results_->count() - 1; i >= 0; --i)
    {
        auto const* row = results_->item(i);
        auto const message = row->data(preview_role::kMessage).toLongLong();
        if (message && row->data(preview_role::kConversation).toLongLong() == conversation && message <= through)
        {
            delete results_->takeItem(i);
        }
    }
    drop_orphan_heading();
}

void sidebar_search::drop_orphan_heading()
{
    auto const last = results_->count() - 1;
    if (last >= 0 && results_->item(last)->data(preview_role::kHeading).toInt() == 2)
    {
        delete results_->takeItem(last);
    }
    refresh_status();
}

void sidebar_search::refresh_status()
{
    auto const query = !input_.text().trimmed().isEmpty();
    auto const has_rows = results_->count() != 0;
    auto const loading = debounce_.isActive() || request_;
    auto const message = chat_.connection_available() ? error_ : QStringLiteral("连接已断开，暂时无法搜索聊天记录");
    status_->setText(query && has_rows ? message : QString{});
    status_->setVisible(!status_->text().isEmpty());
    if (!query && scope_)
    {
        empty_->set_message(QStringLiteral("输入关键词搜索这个会话的消息"), u"search");
    }
    else if (!query || has_rows)
    {
        empty_->set_message();
    }
    else if (!message.isEmpty())
    {
        empty_->set_message(message);
    }
    else if (loading)
    {
        empty_->set_loading(QStringLiteral("正在搜索…"));
    }
    else
    {
        empty_->set_message(QStringLiteral("未找到相关结果"), u"search", QStringLiteral("试试其他关键词"));
    }
}
