#include "contacts_panel.hpp"
#include <chat/text.hpp>
#include "add_contact_dialog.hpp"

#include <algorithm>

#include <QAbstractItemView>
#include <QDialog>
#include <QEvent>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QMenu>
#include <QPushButton>
#include <QScrollBar>
#include <QSignalBlocker>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "empty_state.hpp"
#include "friend_list_model.hpp"
#include "list_dialog.hpp"
#include "list_search.hpp"
#include "icons.hpp"
#include "natural_order.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"

contacts_panel::contacts_panel(QWidget& host, avatar_cache& avatars) : QObject(&host), host_(host), avatars_(avatars)
{
    setup_home();
    setup_add_dialog();
}

QWidget* contacts_panel::dialog_parent() const
{
    if (add_dialog_->isVisible())
    {
        return add_dialog_;
    }
    return dialog_->isVisible() ? dialog_ : nullptr;
}

void contacts_panel::reset(QString const& account, qint64 self_user)
{
    self_user_ = self_user;
    close();
    add_dialog_->reset();
    model_->set_users({});
    friends_->set_account(QStringLiteral("friendGroups/") + account);
    pending_.clear();
    set_requests({}, {}, {});
    friends_->set_query(QString{});
    search_->clear();
    status_->setText(QStringLiteral("暂无好友"));
}

void contacts_panel::set_loading()
{
    status_->setText(QStringLiteral("正在加载好友…"));
    update_status();
    update_actions();
}

void contacts_panel::set_connection_available(bool available)
{
    connection_available_ = available;
    update_actions();
    add_button_->setEnabled(available);
    add_dialog_->set_connection_available(available);
    emit changed();
}

void contacts_panel::refresh_theme() { update_actions(); }

void contacts_panel::close()
{
    add_dialog_->reject();
    dialog_->reject();
}

void contacts_panel::set_groups(QStringList const& groups) { friends_->set_groups(groups); }

void contacts_panel::set_presence(qint64 user, bool online) { model_->set_presence(user, online); }

void contacts_panel::group_menu(QPoint point, QString const& group)
{
    QMenu menu(page_);
    auto* create = menu.addAction(QStringLiteral("新建分组"));
    auto* rename = group.isEmpty() ? nullptr : menu.addAction(QStringLiteral("重命名分组"));
    auto* remove = group.isEmpty() ? nullptr : menu.addAction(QStringLiteral("删除分组"));
    auto* action = menu.exec(view_->viewport()->mapToGlobal(point));
    if (!action || !connection_available_ || !friends_->groups().contains(group))
    {
        return;
    }
    if (action == remove)
    {
        if (confirm_action(page_, QStringLiteral("删除分组"), QStringLiteral("该组好友将移出分组。"), QStringLiteral("删除")) &&
            connection_available_ && friends_->groups().contains(group))
        {
            emit friend_group_delete_requested(group);
        }
        return;
    }
    bool ok = false;
    auto name = prompt_text(page_, action->text(), QStringLiteral("分组名称（最多 32 个字符）"), action == rename ? group : QString{}, ok).trimmed();
    if (!ok || !connection_available_ || (action == rename && !friends_->groups().contains(group)))
    {
        return;
    }
    if (!chat::valid_group_name(name.toStdString(), chat::kDefaultFriendGroup))
    {
        show_status(QStringLiteral("请输入 1–%1 个字符的自定义分组名称").arg(chat::kMaxLabelLength));
        return;
    }
    if (action == create)
    {
        emit friend_group_create_requested(name);
    }
    else
    {
        emit friend_group_rename_requested(group, name);
    }
}

void contacts_panel::friend_menu(QPoint point)
{
    if (!connection_available_)
    {
        return;
    }
    auto const index = view_->indexAt(point);
    auto const* item = model_->user_at(friends_->source_index(index));
    if (!item)
    {
        group_menu(point, index.data(user_model::kFriendGroupRole).toString());
        return;
    }
    auto const user = item->id;
    auto const username = item->username;
    auto const display = item->display_name();
    auto const current_remark = item->remark;
    QMenu menu(page_);
    style_menu_icons(menu, chat_theme::metrics().icon.menu);
    auto* chat = menu.addAction(svg_icon(u"chat", themed("text_secondary"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu}),
                                QStringLiteral("发消息"));
    auto* profile =
        menu.addAction(svg_icon(u"contacts", themed("text_secondary"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu}),
                       QStringLiteral("查看资料"));
    menu.addSeparator();
    auto* remark = menu.addAction(QStringLiteral("编辑备注"));
    auto* move = menu.addMenu(QStringLiteral("移动到分组"));
    for (auto const& name : friends_->groups())
    {
        if (!name.isEmpty())
        {
            auto* group = move->addAction(name);
            group->setData(name);
            group->setEnabled(item->group != name);
        }
    }
    move->menuAction()->setVisible(!move->isEmpty());
    if (!item->group.isEmpty())
    {
        menu.addAction(QStringLiteral("移出分组"))->setData(QString{});
    }
    menu.addSeparator();
    auto* remove = menu.addAction(svg_icon(u"user-minus", themed("danger"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu}),
                                  QStringLiteral("删除好友"));
    auto* action = menu.exec(view_->viewport()->mapToGlobal(point));
    if (!action || !connection_available_ || !is_contact(user))
    {
        return;
    }
    if (action == chat)
    {
        dialog_->accept();
        emit chat_requested(user, username);
        return;
    }
    if (action == profile)
    {
        emit user_details_requested(user, username);
        return;
    }
    if (action == remove)
    {
        if (confirm_contact_removal(page_, display) && connection_available_ && is_contact(user))
        {
            emit remove_requested(user);
        }
        return;
    }
    if (action != remark)
    {
        auto const group = action->data().toString();
        if (friends_->groups().contains(group))
        {
            emit friend_move_requested(user, group);
        }
        return;
    }
    bool ok = false;
    auto value = prompt_text(page_, QStringLiteral("编辑备注"), QStringLiteral("备注（最多 32 个字符，留空恢复用户名）"), current_remark, ok);
    if (!ok || !connection_available_ || !is_contact(user))
    {
        return;
    }
    if (!chat::valid_label(value.toStdString()))
    {
        show_status(QStringLiteral("好友备注最多 %1 个字符").arg(chat::kMaxLabelLength));
        return;
    }
    emit remark_requested(user, value);
}

void contacts_panel::setup_home()
{
    dialog_ = new list_dialog(QStringLiteral("好友"), QStringLiteral("contactsDialog"), host_);
    page_ = new QWidget(dialog_);
    page_->setObjectName(QStringLiteral("contactsPage"));
    dialog_->set_content(*page_);
    auto* contacts_layout = new QVBoxLayout(page_);
    contacts_layout->setContentsMargins(0, 0, 0, 0);
    contacts_layout->setSpacing(0);
    search_ = new QLineEdit(page_);
    search_->setObjectName(QStringLiteral("userSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索好友"));
    search_->setAccessibleName(QStringLiteral("搜索好友"));
    style_search_field(*search_);
    auto* contact_search_layout = new QHBoxLayout;
    contact_search_layout->setContentsMargins(chat_theme::metrics().sidebar.list_search_margins);
    contact_search_layout->addWidget(search_, 1);
    add_button_ = dialog_->add_button(QStringLiteral("添加好友"), QStringLiteral("contactsAddButton"));
    connect(add_button_, &QPushButton::clicked, this, [this] { show_add_dialog(); });
    contacts_layout->addLayout(contact_search_layout);
    auto* friends_layout = new QVBoxLayout;
    friends_layout->setContentsMargins(0, 0, 0, 0);
    friends_layout->setSpacing(0);
    contacts_layout->addLayout(friends_layout, 1);
    status_ = new QLabel(QStringLiteral("暂无好友"), page_);
    status_->setObjectName(QStringLiteral("contactsStatus"));
    status_->setContentsMargins(chat_theme::metrics().sidebar.contacts_status_margins);
    status_->setWordWrap(true);
    friends_layout->addWidget(status_);

    model_ = new user_model(this, &avatars_);
    friends_ = new friend_list_model(*model_);
    connect(friends_,
            &friend_list_model::move_requested,
            this,
            [this](qint64 user, QString group)
            {
                if (connection_available_)
                {
                    emit friend_move_requested(user, group);
                }
            });
    view_ = new QListView(page_);
    view_->setObjectName(QStringLiteral("userList"));
    view_->setAccessibleName(QStringLiteral("好友列表"));
    view_->setModel(friends_);
    view_->setDragDropMode(QAbstractItemView::DragDrop);
    view_->setDefaultDropAction(Qt::CopyAction);
    view_->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(view_, &QWidget::customContextMenuRequested, this, &contacts_panel::friend_menu);
    auto* contacts_delegate = new friend_list_delegate(view_);
    view_->setItemDelegate(contacts_delegate);
    view_->setSelectionMode(QAbstractItemView::SingleSelection);
    view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    view_->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    view_->setMouseTracking(true);
    view_->verticalScrollBar()->setSingleStep(24);
    friends_layout->addWidget(view_, 1);
    empty_ = new empty_state(*view_->viewport(), QStringLiteral("friendsEmpty"));
    update_status();
    status_->setAlignment(Qt::AlignCenter);
    new list_search(
        *search_,
        *view_,
        [this]
        {
            for (int row = 0; row < friends_->rowCount(); ++row)
            {
                if (auto const index = friends_->index(row, 0); !index.data(friend_list_model::kHeaderRole).toBool())
                {
                    return index;
                }
            }
            return QModelIndex{};
        },
        [this](QModelIndex const& index) { select_friend(index); });
    connect(search_, &QLineEdit::textChanged, this, [this](QString const& query) { filter(query); });
    connect(contacts_delegate, &user_delegate::body_clicked, this, [this](QModelIndex const& index) { select_friend(index); });
    connect(view_, &QListView::activated, this, &contacts_panel::select_friend);
    connect(contacts_delegate,
            &user_delegate::avatar_clicked,
            this,
            [this](QModelIndex index)
            {
                auto const* user = model_->user_at(friends_->source_index(index));
                if (user)
                {
                    emit user_details_requested(user->id, user->username);
                }
            });
}

void contacts_panel::setup_add_dialog()
{
    add_dialog_ = new add_contact_dialog(&host_, avatars_, [this](qint64 user) { return relation_note(user); });
    connect(add_dialog_, &add_contact_dialog::search_requested, this, &contacts_panel::user_search_requested);
    connect(add_dialog_, &add_contact_dialog::user_details_requested, this, &contacts_panel::user_details_requested);
}

QString contacts_panel::relation_note(qint64 user) const
{
    if (user == self_user_)
    {
        return QStringLiteral("这是你");
    }
    switch (state(user))
    {
        case chat::friendship_state::kAccepted:
            return QStringLiteral("已是好友");
        case chat::friendship_state::kIncomingPending:
            return QStringLiteral("对方向你发送了好友申请");
        case chat::friendship_state::kOutgoingPending:
            return QStringLiteral("已发出申请，等待对方同意");
        default:
            return QString{};
    }
}

void contacts_panel::set_contacts(QList<user_data> contacts)
{
    auto const selected = view_->currentIndex().data(user_model::kIdRole).toLongLong();
    auto const scroll = view_->verticalScrollBar()->value();
    QHash<qint64, QString> previous_names;
    for (int i = 0; i < model_->rowCount(); ++i)
    {
        auto const* previous = model_->user_at(model_->index(i, 0));
        previous_names.insert(previous->id, previous->display_name());
    }
    for (auto const& contact : contacts)
    {
        auto const name = contact.display_name();
        if (previous_names.take(contact.id) != name)
        {
            emit contact_renamed(contact.id, name);
        }
    }
    for (auto id : previous_names.keys())
    {
        emit contact_removed(id);
    }
    std::ranges::stable_sort(contacts, natural_less, &user_data::display_name);
    model_->set_users(std::move(contacts));
    status_->setText(model_->rowCount() == 0 ? QStringLiteral("暂无好友") : QString{});
    if (selected > 0)
    {
        for (int row = 0; row < friends_->rowCount(); ++row)
        {
            auto const index = friends_->index(row, 0);
            if (index.data(user_model::kIdRole).toLongLong() == selected)
            {
                view_->setCurrentIndex(index);
                break;
            }
        }
    }
    view_->verticalScrollBar()->setValue(scroll);
    filter(search_->text());
    update_actions();
    emit contacts_updated();
    emit changed();
}

void contacts_panel::show_status(QString message)
{
    status_->setText(std::move(message));
    update_status();
}

void contacts_panel::set_search_results(QList<user_data> users, quint64 request) { add_dialog_->show_results(std::move(users), request); }

void contacts_panel::set_search_error(QString message, quint64 request) { add_dialog_->show_error(std::move(message), request); }

void contacts_panel::finish_action(qint64 user, QString error)
{
    auto const pending = pending_.take(user);
    emit action_finished(user, error);
    if (!error.isEmpty())
    {
        emit failed(error);
    }
    else if (pending.first == friend_action::kAdd && !pending.second.isEmpty())
    {
        emit informed(QStringLiteral("已向 %1 发送好友申请，等待对方验证").arg(pending.second));
    }
    update_actions();
    emit changed();
}

void contacts_panel::set_requests(QList<pending_request> incoming, QList<pending_request> outgoing, QString error)
{
    if (!error.isEmpty())
    {
        return;
    }
    incoming_ = std::move(incoming);
    outgoing_ = std::move(outgoing);
    update_actions();
    emit changed();
}

chat::friendship_state contacts_panel::state(qint64 user) const
{
    if (is_contact(user))
    {
        return chat::friendship_state::kAccepted;
    }
    for (auto const& request : incoming_)
    {
        if (request.user.id == user)
        {
            return chat::friendship_state::kIncomingPending;
        }
    }
    for (auto const& request : outgoing_)
    {
        if (request.user.id == user)
        {
            return chat::friendship_state::kOutgoingPending;
        }
    }
    return chat::friendship_state::kNone;
}

void contacts_panel::show()
{
    if (!dialog_->isVisible())
    {
        search_->clear();
    }
    dialog_->present();
    search_->setFocus();
}

void contacts_panel::show_add_dialog() { add_dialog_->open_under(&host_); }

void contacts_panel::filter(QString const& query)
{
    friends_->set_query(query);
    if (model_->rowCount() > 0)
    {
        status_->setText(friends_->rowCount() == 0 ? QStringLiteral("未找到好友") : QString{});
    }
    update_status();
}

void contacts_panel::update_status()
{
    const bool empty = !friends_->rowCount();
    const auto text = status_->text();
    if (empty && text == QStringLiteral("正在加载好友…"))
    {
        empty_->set_loading(text);
    }
    else
    {
        auto const no_friends = text == QStringLiteral("暂无好友");
        empty_->set_message(empty ? text : QString{},
                            no_friends                             ? u"contacts"
                            : text == QStringLiteral("未找到好友") ? u"search"
                                                                   : QStringView{},
                            {},
                            no_friends);
    }
    status_->setVisible(!text.isEmpty() && !empty);
}

void contacts_panel::select_friend(QModelIndex const& index)
{
    if (index.data(friend_list_model::kHeaderRole).toBool())
    {
        friends_->toggle(index);
        return;
    }
    if (!page_->isVisible() || !connection_available_)
    {
        return;
    }
    auto const* item = model_->user_at(friends_->source_index(index));
    if (!item || !is_contact(item->id))
    {
        return;
    }
    dialog_->accept();
    emit chat_requested(item->id, item->username);
}

void contacts_panel::update_actions() { add_dialog_->refresh_notes(); }

void contacts_panel::request_action(qint64 user, QString const& username, friend_action action)
{
    if (!connection_available_ || user <= 0 || pending_.contains(user))
    {
        return;
    }
    auto const required = action == friend_action::kAdd ? chat::friendship_state::kNone : chat::friendship_state::kIncomingPending;
    if (state(user) != required)
    {
        return;
    }
    pending_.insert(user, {action, username});
    switch (action)
    {
        case friend_action::kAdd:
            emit add_requested(user);
            break;
        case friend_action::kAccept:
        case friend_action::kReject:
            emit respond_requested(user, action == friend_action::kAccept);
            break;
    }
    update_actions();
    emit changed();
}

bool contacts_panel::is_contact(qint64 user) const
{
    for (int row = 0; row < model_->rowCount(); ++row)
    {
        if (model_->user_at(model_->index(row, 0))->id == user)
        {
            return true;
        }
    }
    return false;
}

QString contacts_panel::remark(qint64 user) const
{
    for (int i = 0; i < model_->rowCount(); ++i)
    {
        auto const* person = model_->user_at(model_->index(i, 0));
        if (person->id == user)
        {
            return person->remark;
        }
    }
    return {};
}
