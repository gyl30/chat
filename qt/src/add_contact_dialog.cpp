#include "add_contact_dialog.hpp"

#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QPushButton>
#include <QScrollBar>
#include <QVBoxLayout>

#include "theme.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"

add_contact_dialog::add_contact_dialog(QWidget* host, avatar_cache& avatars, std::function<QString(qint64)> relation_note) : QDialog(host)
{
    setObjectName(QStringLiteral("addContactDialog"));
    setWindowTitle(QStringLiteral("添加好友"));
    setAccessibleName(QStringLiteral("添加好友"));
    setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    setMinimumWidth(420);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(16, 4, 16, 16);
    layout->setSpacing(12);
    frame_dialog(*this, false);
    search_ = new QLineEdit(this);
    search_->setObjectName(QStringLiteral("userSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("用户名或昵称"));
    search_->setAccessibleName(QStringLiteral("搜索用户"));
    style_search_field(*search_);
    auto* search_layout = new QHBoxLayout;
    search_layout->addWidget(search_, 1);
    search_button_ = new QPushButton(QStringLiteral("搜索"), this);
    search_button_->setObjectName(QStringLiteral("addContactSearchButton"));
    search_button_->setProperty("primary", true);
    search_button_->setAutoDefault(false);
    search_button_->setEnabled(false);
    search_layout->addWidget(search_button_);
    layout->addLayout(search_layout);
    status_ = new QLabel(this);
    status_->setTextFormat(Qt::PlainText);
    status_->setWordWrap(true);
    status_->setObjectName(QStringLiteral("addUsersStatus"));
    status_->hide();
    layout->addWidget(status_);

    users_ = new user_model(this, &avatars);
    view_ = new QListView(this);
    view_->setObjectName(QStringLiteral("userList"));
    view_->setAccessibleName(QStringLiteral("用户搜索结果"));
    view_->setModel(users_);
    auto* delegate = new user_delegate(view_,
                                       [relation_note = std::move(relation_note)](QModelIndex const& index)
                                       { return relation_note(index.data(user_model::kIdRole).toLongLong()); });
    view_->setItemDelegate(delegate);
    view_->setSelectionMode(QAbstractItemView::SingleSelection);
    view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    view_->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    view_->setMouseTracking(true);
    view_->verticalScrollBar()->setSingleStep(24);
    view_->hide();
    layout->addWidget(view_);
    view_->installEventFilter(this);

    connect(search_button_, &QPushButton::clicked, this, &add_contact_dialog::search);
    connect(search_, &QLineEdit::returnPressed, search_button_, &QPushButton::click);
    connect(search_,
            &QLineEdit::textChanged,
            this,
            [this]
            {
                ++request_;
                clear_results();
                search_button_->setEnabled(connection_available_ && !search_->text().trimmed().isEmpty());
                set_status(connection_available_ ? QString{} : QStringLiteral("当前离线"));
            });
    connect(this, &QDialog::finished, this, [this] { ++request_; });
    connect(delegate,
            &user_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            {
                if (auto const* item = users_->user_at(index))
                {
                    emit user_details_requested(item->id, item->username);
                }
            });
    connect(delegate,
            &user_delegate::body_clicked,
            this,
            [this](QModelIndex const& index)
            {
                view_->setCurrentIndex(index);
                select(index);
            });
}

void add_contact_dialog::open_under(QWidget* parent)
{
    if (isVisible())
    {
        raise();
        activateWindow();
        return;
    }
    setParent(parent, Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    search_->clear();
    clear_results();
    set_status(connection_available_ ? QString{} : QStringLiteral("当前离线"));
    open();
    search_->setFocus();
}

void add_contact_dialog::reset()
{
    ++request_;
    clear_results();
    search_->clear();
    set_status();
}

void add_contact_dialog::set_connection_available(bool available)
{
    connection_available_ = available;
    search_->setEnabled(available);
    search_button_->setEnabled(available && !search_->text().trimmed().isEmpty());
    if (!available)
    {
        ++request_;
        clear_results();
        set_status(QStringLiteral("当前离线"));
    }
    else if (users_->rowCount() == 0)
    {
        set_status();
    }
}

void add_contact_dialog::refresh_notes() { view_->viewport()->update(); }

void add_contact_dialog::show_results(QList<user_data> users, quint64 request)
{
    if (!isVisible() || request != request_)
    {
        return;
    }
    users_->set_users(std::move(users));
    auto const count = users_->rowCount();
    view_->setFixedHeight(std::min(count, 6) * chat_theme::kUserRowHeight);
    view_->setVisible(count > 0);
    search_button_->setEnabled(true);
    set_status(count ? QString{} : QStringLiteral("未找到用户"));
}

void add_contact_dialog::show_error(QString message, quint64 request)
{
    if (!isVisible() || request != request_)
    {
        return;
    }
    clear_results();
    search_button_->setEnabled(true);
    set_status(std::move(message));
}

void add_contact_dialog::search()
{
    if (!search_button_->isEnabled())
    {
        return;
    }
    search_button_->setEnabled(false);
    clear_results();
    set_status(QStringLiteral("正在搜索…"));
    emit search_requested(search_->text().trimmed(), ++request_);
}

void add_contact_dialog::select(QModelIndex const& index)
{
    if (!isVisible() || !connection_available_)
    {
        return;
    }
    if (auto const* item = users_->user_at(index))
    {
        emit user_details_requested(item->id, item->username);
    }
}

void add_contact_dialog::clear_results()
{
    users_->set_users({});
    view_->hide();
}

void add_contact_dialog::set_status(QString message)
{
    status_->setText(std::move(message));
    status_->setVisible(!status_->text().isEmpty());
    adjustSize();
}

bool add_contact_dialog::eventFilter(QObject* object, QEvent* event)
{
    if (object == view_ && event->type() == QEvent::KeyPress)
    {
        auto const key = static_cast<QKeyEvent*>(event)->key();
        if (key == Qt::Key_Return || key == Qt::Key_Enter)
        {
            select(view_->currentIndex());
            return true;
        }
    }
    return QDialog::eventFilter(object, event);
}
