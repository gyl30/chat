#include "add_contact_dialog.hpp"

#include <algorithm>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QScrollBar>
#include <QVBoxLayout>

#include "dialog_intro.hpp"
#include "natural_order.hpp"
#include "theme.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"
#include "smooth_scroll.hpp"

add_contact_dialog::add_contact_dialog(QWidget* host, avatar_cache& avatars, std::function<QString(qint64)> relation_note) : QDialog(host)
{
    setObjectName(QStringLiteral("addContactDialog"));
    setWindowTitle(QStringLiteral("添加好友"));
    setAccessibleName(QStringLiteral("添加好友"));
    setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().profile.add_contact_margins);
    layout->setSpacing(0);
    frame_dialog(*this, false);
    auto* top = new QVBoxLayout;
    top->setContentsMargins(chat_theme::metrics().dialog.padding, 4, chat_theme::metrics().dialog.padding, 8);
    top->setSpacing(chat_theme::metrics().dialog.spacing);
    search_ = new QLineEdit(this);
    search_->setObjectName(QStringLiteral("userSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("用户名或昵称，按回车查找"));
    search_->setAccessibleName(QStringLiteral("搜索用户"));
    style_search_field(*search_);
    top->addWidget(search_);
    layout->addLayout(top);
    auto* body = new QWidget(this);
    auto* body_layout = new QVBoxLayout(body);
    body_layout->setContentsMargins(0, 0, 0, 0);
    body_layout->setSpacing(0);
    intro_ = new dialog_intro(
        u"user-plus", QStringLiteral("查找想添加的人"), QStringLiteral("输入对方的用户名或昵称后按回车查找，找到后点击查看资料并添加"), body);
    intro_->setContentsMargins(chat_theme::metrics().dialog.padding, 0, chat_theme::metrics().dialog.padding, 0);
    body_layout->addWidget(intro_, 1, Qt::AlignVCenter);
    layout->addWidget(body, 1);

    users_ = new user_model(this, &avatars);
    view_ = new QListView(body);
    view_->setObjectName(QStringLiteral("userList"));
    view_->setAccessibleName(QStringLiteral("用户搜索结果"));
    view_->setModel(users_);
    view_->setFrameShape(QFrame::NoFrame);
    auto* delegate = new user_delegate(view_,
                                       [relation_note = std::move(relation_note)](QModelIndex const& index)
                                       { return relation_note(index.data(user_model::kIdRole).toLongLong()); });
    view_->setItemDelegate(delegate);
    view_->setSelectionMode(QAbstractItemView::SingleSelection);
    view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    smooth_scroll::attach(*view_);
    view_->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    view_->setMouseTracking(true);
    view_->verticalScrollBar()->setSingleStep(24);
    view_->hide();
    body_layout->addWidget(view_, 1);
    view_->installEventFilter(this);

    connect(search_, &QLineEdit::returnPressed, this, &add_contact_dialog::search);
    connect(search_,
            &QLineEdit::textChanged,
            this,
            [this]
            {
                if (!search_->text().trimmed().isEmpty())
                {
                    return;
                }
                ++request_;
                query_.clear();
                clear_results();
                set_status();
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
    query_.clear();
    clear_results();
    if (connection_available_)
    {
        set_status();
    }
    else
    {
        set_status(QStringLiteral("当前离线"), QStringLiteral("恢复连接后即可查找用户"));
    }
    setFixedSize(chat_theme::metrics().dialog.narrow_width, list_dialog_height(*parent));
    open();
    search_->setFocus();
}

void add_contact_dialog::reset()
{
    ++request_;
    clear_results();
    search_->clear();
    query_.clear();
    set_status();
}

void add_contact_dialog::set_connection_available(bool available)
{
    connection_available_ = available;
    search_->setEnabled(available);
    if (!available)
    {
        ++request_;
        clear_results();
        set_status(QStringLiteral("当前离线"), QStringLiteral("恢复连接后即可查找用户"));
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
    std::ranges::stable_sort(users,
                             [this](user_data const& a, user_data const& b)
                             {
                                 auto const exact_a = a.username.compare(query_, Qt::CaseInsensitive) == 0;
                                 auto const exact_b = b.username.compare(query_, Qt::CaseInsensitive) == 0;
                                 return exact_a != exact_b ? exact_a : natural_less(a.display_name(), b.display_name());
                             });
    users_->set_users(std::move(users));
    auto const count = users_->rowCount();
    view_->setVisible(count > 0);
    intro_->setVisible(count == 0);
    if (count == 0)
    {
        set_status(QStringLiteral("没有找到“%1”").arg(query_), QStringLiteral("检查拼写，或换成对方的用户名试试"));
    }
}

void add_contact_dialog::show_error(QString message, quint64 request)
{
    if (!isVisible() || request != request_)
    {
        return;
    }
    clear_results();
    set_status(std::move(message), {}, true);
}

void add_contact_dialog::search()
{
    auto const query = search_->text().trimmed();
    if (!connection_available_ || query.isEmpty())
    {
        return;
    }
    query_ = query;
    if (view_->isHidden())
    {
        set_status(QStringLiteral("正在搜索…"));
    }
    emit search_requested(query_, ++request_);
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

void add_contact_dialog::set_status(QString message, QString hint, bool error)
{
    if (message.isEmpty())
    {
        intro_->reset();
    }
    else
    {
        intro_->set_message(std::move(message), std::move(hint), error);
    }
    view_->hide();
    intro_->show();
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
