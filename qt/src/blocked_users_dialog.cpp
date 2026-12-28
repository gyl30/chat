#include "blocked_users_dialog.hpp"

#include <QHBoxLayout>
#include <QItemSelectionModel>
#include <QLabel>
#include <QListView>
#include <QPushButton>
#include <QVBoxLayout>

#include "blocked_users.hpp"
#include "chat_widget.hpp"
#include "empty_state.hpp"
#include "theme.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"

blocked_users_dialog::blocked_users_dialog(chat_widget& chat, QWidget* parent) : QDialog(parent), chat_(chat), blocks_(chat.blocks())
{
    setObjectName(QStringLiteral("blockedUsersDialog"));
    setWindowTitle(QStringLiteral("黑名单"));
    setAccessibleName(QStringLiteral("黑名单"));
    resize(chat_theme::metrics().dialog.narrow_width, 440);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);

    auto* intro = new QLabel(QStringLiteral("被拉黑的用户无法给你发消息、加你为好友或拉你进群，你也不能给对方发消息。"), this);
    intro->setObjectName(QStringLiteral("settingsHint"));
    intro->setWordWrap(true);
    layout->addWidget(intro);

    model_ = new user_model(this, &chat.avatars());
    list_ = new QListView(this);
    list_->setObjectName(QStringLiteral("blockedUsersList"));
    list_->setAccessibleName(QStringLiteral("已拉黑的用户"));
    list_->setModel(model_);
    list_->setItemDelegate(
        new user_delegate(list_, [](QModelIndex const& index) { return QStringLiteral("@") + index.data(user_model::kUsernameRole).toString(); }));
    list_->setUniformItemSizes(true);
    list_->setFrameShape(QFrame::NoFrame);
    list_->setSelectionMode(QAbstractItemView::SingleSelection);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->setMouseTracking(true);
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("blockedUsersEmpty"));

    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("blockedUsersStatus"));
    status_->setTextFormat(Qt::PlainText);
    status_->setWordWrap(true);
    status_->hide();
    layout->addWidget(status_);

    auto* actions = new QHBoxLayout;
    actions->addStretch();
    unblock_ = new QPushButton(QStringLiteral("取消拉黑"), this);
    unblock_->setObjectName(QStringLiteral("unblockUserButton"));
    unblock_->setAutoDefault(false);
    actions->addWidget(unblock_);
    layout->addLayout(actions);

    connect(unblock_, &QPushButton::clicked, this, &blocked_users_dialog::unblock_selected);
    connect(list_, &QListView::activated, this, &blocked_users_dialog::unblock_selected);
    connect(list_->selectionModel(), &QItemSelectionModel::currentChanged, this, &blocked_users_dialog::update_actions);
    connect(&blocks_, &blocked_users::changed, this, &blocked_users_dialog::refresh);
    connect(&chat_, &chat_widget::connection_availability_changed, this, &blocked_users_dialog::update_actions);
    connect(&blocks_,
            &blocked_users::action_finished,
            this,
            [this](qint64, bool, QString const& error)
            {
                status_->setText(error.isEmpty() ? QString{} : QStringLiteral("取消拉黑失败：%1").arg(error));
                status_->setVisible(!error.isEmpty());
            });
    refresh();
    blocks_.refresh();
}

void blocked_users_dialog::refresh()
{
    auto const* current = model_->user_at(list_->currentIndex());
    auto const selected = current ? current->id : 0;
    model_->set_users(blocks_.users());
    for (int row = 0; row < model_->rowCount(); ++row)
    {
        if (auto const index = model_->index(row, 0); index.data(user_model::kIdRole).toLongLong() == selected)
        {
            list_->setCurrentIndex(index);
        }
    }
    if (model_->rowCount() > 0)
    {
        empty_->set_message();
    }
    else if (!blocks_.loaded() && blocks_.error().isEmpty())
    {
        empty_->set_loading(QStringLiteral("正在加载黑名单…"));
    }
    else
    {
        empty_->set_message(blocks_.error().isEmpty() ? QStringLiteral("黑名单为空") : blocks_.error(),
                            u"ban",
                            blocks_.error().isEmpty() ? QStringLiteral("在用户资料页选择“拉黑”后，对方会出现在这里") : QString{});
    }
    update_actions();
}

void blocked_users_dialog::update_actions()
{
    auto const* user = model_->user_at(list_->currentIndex());
    unblock_->setEnabled(chat_.connection_available() && user && !blocks_.pending(user->id));
}

void blocked_users_dialog::unblock_selected()
{
    auto const* user = model_->user_at(list_->currentIndex());
    if (!user || !chat_.connection_available() || blocks_.pending(user->id))
    {
        return;
    }
    auto const id = user->id;
    if (confirm_action(this,
                       QStringLiteral("取消拉黑"),
                       QStringLiteral("取消拉黑 %1？对方将可以再次给你发消息、加你为好友或拉你进群。").arg(user->display_name()),
                       QStringLiteral("取消拉黑")) &&
        chat_.connection_available())
    {
        blocks_.request(id, false);
    }
}
