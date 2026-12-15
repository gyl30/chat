#include "empty_state.hpp"
#include "message_search_dialog.hpp"
#include "avatar.hpp"
#include "theme.hpp"

#include <QClipboard>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QMenu>
#include <QPushButton>
#include <QItemSelectionModel>
#include <QSet>
#include <QShortcut>
#include <QSortFilterProxyModel>
#include <QTimer>
#include <QVBoxLayout>

#include "message_delegate.hpp"
#include "message_model.hpp"

class message_search_results_model final : public QSortFilterProxyModel
{
   public:
    explicit message_search_results_model(QObject* parent) : QSortFilterProxyModel(parent) {}
    void clear_hits()
    {
        hits_.clear();
        refilter();
    }
    void include_hits(QList<qint64> const& ids)
    {
        for (auto id : ids)
        {
            hits_.insert(id);
        }
        refilter();
    }

   protected:
    bool filterAcceptsRow(int row, QModelIndex const& parent) const override
    {
        auto const index = sourceModel()->index(row, 0, parent);
        return hits_.contains(index.data(message_model::kIdRole).toLongLong()) && !index.data(message_model::kDeletedRole).toBool();
    }

   private:
    void refilter()
    {
#if QT_VERSION >= QT_VERSION_CHECK(6, 10, 0)
        beginFilterChange();
        endFilterChange();
#else
        invalidateFilter();
#endif
    }

    QSet<qint64> hits_;
};

message_search_dialog::message_search_dialog(
    qint64 conversation, qint64 self_user, bool group, QString const& title, QString const& query, QWidget* parent, avatar_cache* avatars)
    : QDialog(parent), conversation_(conversation), group_(group)
{
    setObjectName(QStringLiteral("messageSearchDialog"));
    setWindowTitle(title + QStringLiteral(" · 当前会话搜索"));
    resize(700, 600);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    layout->setContentsMargins(chat_theme::kDialogPadding, chat_theme::kDialogPadding, chat_theme::kDialogPadding, chat_theme::kDialogPadding);
    layout->setSpacing(chat_theme::kDialogSpacing);
    auto* search_row = new QHBoxLayout;
    search_row->setSpacing(chat_theme::kDialogSpacing);
    input_ = new QLineEdit(this);
    input_->setObjectName(QStringLiteral("messageSearchEdit"));
    input_->setAccessibleName(QStringLiteral("消息搜索关键词"));
    style_search_field(*input_);
    input_->setPlaceholderText(QStringLiteral("搜索聊天记录"));
    input_->setMaxLength(256);
    auto* search_button = new QPushButton(QStringLiteral("搜索"), this);
    search_button->setObjectName(QStringLiteral("searchMessagesButton"));
    search_button->setProperty("primary", true);
    search_button->setAutoDefault(false);
    search_button->setEnabled(false);
    search_row->addWidget(input_, 1);
    search_row->addWidget(search_button);
    layout->addLayout(search_row);
    status_ = new QLabel(this);
    status_->setTextFormat(Qt::PlainText);
    status_->hide();
    status_->setObjectName(QStringLiteral("messageSearchStatus"));
    status_->setWordWrap(true);
    layout->addWidget(status_);
    count_ = new QLabel(this);
    count_->setObjectName(QStringLiteral("messageSearchCount"));
    count_->setWordWrap(true);
    layout->addWidget(count_);
    messages_ = new message_model(this, avatars);
    messages_->set_self_user(self_user);
    messages_->reset(conversation_, group_);
    visible_messages_ = new message_search_results_model(this);
    visible_messages_->setSourceModel(messages_);
    results_ = new QListView(this);
    results_->setObjectName(QStringLiteral("messageSearchResults"));
    results_->setAccessibleName(QStringLiteral("消息搜索结果"));
    results_->setModel(visible_messages_);
    results_->setItemDelegate(new message_delegate(results_, nullptr, avatars));
    results_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    results_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    results_->setContextMenuPolicy(Qt::CustomContextMenu);
    layout->addWidget(results_, 1);
    empty_ = new empty_state(*results_->viewport(), QStringLiteral("messageSearchEmpty"));
    more_button_ = new QPushButton(QStringLiteral("更早的结果"), this);
    more_button_->setObjectName(QStringLiteral("moreSearchResultsButton"));
    more_button_->setAutoDefault(false);
    more_button_->hide();
    layout->addWidget(more_button_, 0, Qt::AlignRight);
    connect(search_button, &QPushButton::clicked, this, [this] { request_search(false); });
    connect(input_, &QLineEdit::returnPressed, search_button, &QPushButton::click);
    auto const activate = [this](QModelIndex const& index)
    {
        auto const id = index.data(message_model::kIdRole).toLongLong();
        if (id > 0)
        {
            emit message_activated(id);
        }
    };
    for (const auto direction : {-1, 1})
    {
        const auto sequence = direction > 0 ? QKeySequence(Qt::Key_F3) : QKeySequence(Qt::SHIFT | Qt::Key_F3);
        auto* shortcut = new QShortcut(sequence, this);
        connect(shortcut,
                &QShortcut::activated,
                this,
                [this, direction]
                {
                    const int count = visible_messages_->rowCount();
                    if (count && query_ == input_->text().trimmed())
                    {
                        const int current = results_->currentIndex().row();
                        const auto next =
                            visible_messages_->index(current < 0 ? (direction > 0 ? 0 : count - 1) : (current + direction + count) % count, 0);
                        results_->setCurrentIndex(next);
                        results_->scrollTo(next);
                        results_->setFocus();
                    }
                });
    }
    connect(results_, &QListView::activated, this, activate);
    connect(results_, &QListView::doubleClicked, this, activate);
    connect(more_button_, &QPushButton::clicked, this, [this] { request_search(true); });
    connect(input_,
            &QLineEdit::textChanged,
            this,
            [this, search_button]
            {
                auto const text = input_->text().trimmed();
                search_button->setEnabled(!text.isEmpty());
                if (!query_.isEmpty() && text != query_)
                {
                    query_.clear();
                    next_before_ = 0;
                    visible_messages_->clear_hits();
                    messages_->reset(conversation_, group_);
                    more_button_->hide();
                    status_->hide();
                    empty_->set_message();
                    refresh_count();
                }
            });
    connect(results_,
            &QListView::customContextMenuRequested,
            this,
            [this](QPoint const& point)
            {
                QPersistentModelIndex const index(results_->indexAt(point));
                if (!index.isValid())
                {
                    return;
                }
                QMenu menu(this);
                connect(this, &QDialog::finished, &menu, &QMenu::close);
                auto* copy = menu.addAction(QStringLiteral("复制"));
                if (menu.exec(results_->viewport()->mapToGlobal(point)) == copy && index.isValid())
                {
                    QGuiApplication::clipboard()->setText(index.data(message_model::kTextRole).toString());
                }
            });
    input_->setFocus(Qt::OtherFocusReason);
    refresh_count();
    if (!query.isEmpty())
    {
        input_->setText(query);
        QTimer::singleShot(0, this, [this] { request_search(false); });
    }
}

void message_search_dialog::request_search(bool older)
{
    if (!older)
    {
        auto text = input_->text().trimmed();
        if (text.isEmpty())
        {
            return;
        }
        query_ = std::move(text);
        before_ = 0;
        next_before_ = 0;
        visible_messages_->clear_hits();
        messages_->reset(conversation_, group_);
        more_button_->hide();
    }
    else
    {
        before_ = next_before_;
    }
    more_button_->setEnabled(false);
    empty_->set_message();
    status_->setText(QStringLiteral("正在搜索…"));
    status_->show();
    refresh_count();
    messages_->begin_page();
    emit search_requested(query_, before_);
}

void message_search_dialog::update_poll(chat::poll_update const& update)
{
    if (conversation_ == update.conversation)
    {
        messages_->set_poll(update.message, update.summary);
    }
}

void message_search_dialog::set_members(qint64 conversation, QList<member_data> const& members, QString const& error)
{
    if (group_ && conversation == conversation_ && error.isEmpty())
    {
        messages_->set_members(members);
    }
}

void message_search_dialog::set_read_message(qint64 conversation, qint64 user, qint64 message)
{
    if (conversation == conversation_)
    {
        messages_->set_read_message(user, message);
    }
}

void message_search_dialog::set_reactions(qint64 conversation, qint64 message, qint64 revision, QList<reaction_data> reactions, QString const& error)
{
    if (conversation == conversation_ && message > 0 && error.isEmpty())
    {
        messages_->set_reactions(message, revision, std::move(reactions));
    }
}

void message_search_dialog::update_message(qint64 conversation, message_data message, QString const& error)
{
    if (conversation != conversation_ || message.conversation != conversation_ || message.id <= 0 || !error.isEmpty())
    {
        return;
    }
    auto const previous = selection();
    messages_->add_message(message);
    messages_->update_message(message);
    restore_selection(previous);
    refresh_count();
}

void message_search_dialog::set_results(qint64 conversation,
                                        QString const& query,
                                        qint64 before,
                                        QList<message_data> messages,
                                        read_positions positions,
                                        bool has_more,
                                        QString const& error_message)
{
    if (conversation != conversation_ || query != query_ || before != before_)
    {
        return;
    }
    if (!error_message.isEmpty())
    {
        messages_->end_page();
        status_->setText(error_message);
        status_->show();
        more_button_->setEnabled(next_before_ > 0);
        more_button_->setVisible(next_before_ > 0);
        refresh_count();
        return;
    }
    auto const previous = selection();
    qint64 page_boundary = 0;
    QList<qint64> hits;
    for (auto const& message : messages)
    {
        if (message.conversation == conversation_ && message.id > 0)
        {
            hits.push_back(message.id);
            if (page_boundary == 0 || message.id < page_boundary)
            {
                page_boundary = message.id;
            }
        }
    }
    visible_messages_->include_hits(hits);
    messages_->merge_messages(std::move(messages));
    messages_->set_read_positions(std::move(positions));
    next_before_ = has_more ? page_boundary : 0;
    more_button_->setEnabled(next_before_ > 0);
    more_button_->setVisible(next_before_ > 0);
    status_->setText(before == 0 && hits.isEmpty() ? QStringLiteral("未找到相关消息") : QString{});
    status_->hide();
    empty_->set_message(status_->text(), u"search");
    restore_selection(previous);
    refresh_count();
    if (before == 0)
    {
        results_->scrollToBottom();
    }
}

message_search_dialog::selection_state message_search_dialog::selection() const
{
    selection_state state;
    auto const current = results_->currentIndex();
    state.current = current.data(message_model::kIdRole).toLongLong();
    state.row = current.row();
    auto const selected = results_->selectionModel()->selectedRows();
    if (!selected.isEmpty())
    {
        state.selected = selected.front().data(message_model::kIdRole).toLongLong();
    }
    return state;
}

void message_search_dialog::restore_selection(selection_state const& previous)
{
    auto* selection = results_->selectionModel();
    auto const count = visible_messages_->rowCount();
    if (count == 0)
    {
        selection->clear();
        return;
    }
    if (previous.current == 0 && previous.selected == 0)
    {
        return;
    }
    auto find = [&](qint64 id)
    {
        for (int row = 0; row < count; ++row)
        {
            auto index = visible_messages_->index(row, 0);
            if (index.data(message_model::kIdRole).toLongLong() == id)
            {
                return index;
            }
        }
        return QModelIndex{};
    };
    auto current = find(previous.current);
    if (!current.isValid())
    {
        current = visible_messages_->index(qBound(0, previous.row, count - 1), 0);
    }
    selection->clearSelection();
    selection->setCurrentIndex(current, QItemSelectionModel::NoUpdate);
    if (previous.selected > 0)
    {
        auto selected = find(previous.selected);
        if (!selected.isValid())
        {
            selected = current;
        }
        selection->select(selected, QItemSelectionModel::ClearAndSelect | QItemSelectionModel::Rows);
    }
}

void message_search_dialog::refresh_count()
{
    auto const count = visible_messages_->rowCount();
    if (!count && !query_.isEmpty() && status_->isHidden() && empty_->isHidden())
    {
        status_->setText(QStringLiteral("未找到相关消息"));
        empty_->set_message(status_->text(), u"search");
    }
    if (count > 0)
    {
        empty_->set_message();
    }
    count_->setText(QStringLiteral("已加载 %1 条").arg(count));
    count_->setVisible(count > 0 && status_->isHidden());
}
