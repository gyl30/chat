#include "group_requests_page.hpp"

#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QListWidget>
#include <QPushButton>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QTimer>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "theme.hpp"
#include "user_delegate.hpp"

group_requests_page::group_requests_page(avatar_cache* avatars, QWidget* parent) : QWidget(parent), avatars_(avatars)
{
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    status_ = new QLabel(QStringLiteral("正在加载申请…"), this);
    status_->setObjectName(QStringLiteral("groupJoinRequestsStatus"));
    status_->setWordWrap(true);
    status_->setContentsMargins(chat_theme::kDialogPadding, 16, chat_theme::kDialogPadding, 8);
    layout->addWidget(status_);

    list_ = new QListWidget(this);
    list_->setObjectName(QStringLiteral("groupJoinRequestsList"));
    list_->setAccessibleName(QStringLiteral("待处理入群申请"));
    auto* delegate = new user_delegate(list_, {}, user_delegate::layout::kCompact);
    list_->setItemDelegate(delegate);
    list_->setUniformItemSizes(true);
    list_->setFrameShape(QFrame::NoFrame);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->setMouseTracking(true);
    list_->installEventFilter(this);
    list_->viewport()->installEventFilter(this);
    layout->addWidget(list_, 1);
    connect(delegate,
            &user_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            {
                auto* item = list_->item(index.row());
                emit user_requested(item->data(Qt::UserRole).toLongLong(), item->text());
            });
    if (avatars_)
    {
        connect(avatars_,
                &avatar_cache::changed,
                this,
                [this](qint64 user)
                {
                    for (int row = 0; row < list_->count(); ++row)
                    {
                        auto* item = list_->item(row);
                        if (item->data(Qt::UserRole).toLongLong() == user)
                        {
                            item->setData(Qt::DecorationRole, avatars_->image(user));
                        }
                    }
                });
    }

    auto* decisions = new QHBoxLayout;
    decisions->setContentsMargins(16, 0, 16, 0);
    decisions->setSpacing(chat_theme::kDialogSpacing);
    decisions->addStretch();
    accept_ = new QPushButton(QStringLiteral("通过申请"), this);
    accept_->setObjectName(QStringLiteral("groupAcceptRequestButton"));
    accept_->setProperty("primary", true);
    reject_ = new QPushButton(QStringLiteral("拒绝申请"), this);
    reject_->setObjectName(QStringLiteral("groupRejectRequestButton"));
    for (auto* button : {accept_, reject_})
    {
        button->setAutoDefault(false);
        decisions->addWidget(button);
    }
    layout->addLayout(decisions);
    more_ = new QPushButton(QStringLiteral("加载更多申请"), this);
    more_->setObjectName(QStringLiteral("groupMoreRequestsButton"));
    more_->setAutoDefault(false);
    layout->addWidget(more_);

    connect(list_, &QListWidget::currentRowChanged, this, &group_requests_page::selection_changed);
    connect(accept_, &QPushButton::clicked, this, [this] { emit response_requested(current_user(), true); });
    connect(reject_, &QPushButton::clicked, this, [this] { emit response_requested(current_user(), false); });
    connect(more_, &QPushButton::clicked, this, [this] { emit more_requested(next_); });
}

qint64 group_requests_page::count() const { return list_->count(); }

qint64 group_requests_page::current_user() const { return list_->currentItem()->data(Qt::UserRole).toLongLong(); }

void group_requests_page::begin_refresh()
{
    next_ = 0;
    status_->setText(QStringLiteral("正在加载申请…"));
}

void group_requests_page::show_load_error() { status_->setText(list_->count() == 0 ? QStringLiteral("无法加载申请") : QString{}); }

void group_requests_page::clear()
{
    next_ = 0;
    if (list_->count() > 0)
    {
        QSignalBlocker blocked(list_);
        list_->clear();
    }
}

void group_requests_page::show_requests(QList<user_data> const& users, qint64 next, bool older)
{
    auto const selected = list_->currentItem() ? current_user() : 0;
    auto const selected_visible = list_->currentItem() && list_->viewport()->rect().intersects(list_->visualItemRect(list_->currentItem()));
    auto const scroll_position = list_->verticalScrollBar()->value();
    if (!older)
    {
        list_->clear();
    }
    for (auto const& user : users)
    {
        if (avatars_)
        {
            avatars_->observe(user.id, user.avatar);
        }
        auto* item = new QListWidgetItem(user.display_name(), list_);
        item->setData(Qt::UserRole, user.id);
        auto const status = QStringLiteral("待审批");
        item->setData(Qt::StatusTipRole, status);
        item->setData(Qt::AccessibleTextRole, user.username + QStringLiteral(" · ") + status);
        item->setData(Qt::DecorationRole, avatars_ ? avatars_->image(user.id) : QPixmap{});
        item->setToolTip(user.username);
        if (user.id == selected)
        {
            list_->setCurrentItem(item);
        }
    }
    list_->doItemsLayout();
    list_->verticalScrollBar()->setValue(scroll_position);
    if (selected_visible && list_->currentItem())
    {
        list_->scrollToItem(list_->currentItem());
    }
    next_ = next;
    status_->setText(list_->count() == 0 ? QStringLiteral("暂无待处理申请") : QString{});
}

void group_requests_page::apply_permissions(bool can_manage, bool enabled)
{
    accept_->setEnabled(enabled && list_->currentItem());
    reject_->setEnabled(enabled && list_->currentItem());
    more_->setEnabled(enabled && next_ > 0);
    accept_->setVisible(can_manage && list_->count() > 0);
    reject_->setVisible(can_manage && list_->count() > 0);
    more_->setVisible(can_manage && next_ > 0);
    status_->setVisible(can_manage && !status_->text().isEmpty());
}

bool group_requests_page::eventFilter(QObject* object, QEvent* event)
{
    if (event->type() == QEvent::Resize && object == list_->viewport())
    {
        QTimer::singleShot(0,
                           list_,
                           [this]
                           {
                               if (list_->hasFocus() && list_->currentItem())
                               {
                                   list_->scrollToItem(list_->currentItem());
                               }
                           });
    }
    if (event->type() == QEvent::KeyPress && object == list_)
    {
        auto* key = static_cast<QKeyEvent*>(event);
        if (key->key() == Qt::Key_Return || key->key() == Qt::Key_Enter)
        {
            if (auto* item = list_->currentItem())
            {
                emit user_requested(item->data(Qt::UserRole).toLongLong(), item->text());
            }
            return true;
        }
    }
    return QWidget::eventFilter(object, event);
}
