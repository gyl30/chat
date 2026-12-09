#include "contacts_panel.hpp"

#include <algorithm>

#include <QAbstractItemView>
#include <QDialog>
#include <QEvent>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QKeySequence>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QListWidget>
#include <QMenu>
#include <QPushButton>
#include <QScrollBar>
#include <QShortcut>
#include <QSignalBlocker>
#include <QStackedWidget>
#include <QTabWidget>
#include <QToolButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "conversation_model.hpp"
#include "empty_state.hpp"
#include "friend_list_model.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"

contacts_panel::contacts_panel(QWidget& host, avatar_cache& avatars, conversation_model const& rooms)
    : QObject(&host), host_(host), avatars_(avatars), rooms_(rooms)
{
    setup_home();
    setup_add_dialog();
    setup_requests();
    for (auto* button : {requests_button_, accept_button_, reject_button_, cancel_button_})
    {
        button->installEventFilter(this);
    }
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 user)
            {
                for (auto* list : {incoming_list_, outgoing_list_})
                {
                    for (int row = 0; row < list->count(); ++row)
                    {
                        auto* item = list->item(row);
                        if (item->data(Qt::UserRole).toLongLong() == user)
                        {
                            item->setData(Qt::DecorationRole, avatars_.image(user));
                        }
                    }
                }
            });
}

QWidget* contacts_panel::dialog_parent() const { return add_dialog_->isVisible() ? add_dialog_ : dialog_->isVisible() ? dialog_ : nullptr; }

void contacts_panel::reset(QString const& account, qint64 self_user)
{
    self_user_ = self_user;
    clear_feedback();
    close();
    ++add_request_;
    model_->set_users({});
    friends_->set_account(QStringLiteral("friendGroups/") + account);
    pending_.clear();
    set_requests({}, {}, {});
    friends_->set_query(QString{});
    search_->clear();
    status_->setText(QStringLiteral("暂无好友"));
    add_users_->set_users({});
    add_search_->clear();
    set_add_status();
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
    add_search_->setEnabled(available);
    add_button_->setEnabled(available);
    add_search_button_->setEnabled(available && !add_search_->text().trimmed().isEmpty());
    if (!available)
    {
        ++add_request_;
        add_users_->set_users({});
        add_users_view_->hide();
        set_add_status(QStringLiteral("当前离线"));
    }
    else if (add_users_->rowCount() == 0)
    {
        set_add_status();
    }
    emit changed();
}

void contacts_panel::refresh_theme()
{
    add_button_->setIcon(svg_icon(u"user-plus", themed("text_secondary"), QSize(20, 20)));
    requests_icon_->setPixmap(svg_icon(u"user-plus", themed("text_secondary"), QSize(22, 22)).pixmap(22, 22));
    requests_arrow_->setPixmap(svg_icon(u"chevron-right", themed("text_secondary"), QSize(16, 16)).pixmap(16, 16));
    update_actions();
}

void contacts_panel::close()
{
    dialog_->reject();
    add_dialog_->reject();
}

void contacts_panel::show_feedback(QString const& message)
{
    if (dialog_->isVisible())
    {
        feedback_->setVisible(!message.isEmpty());
        feedback_->show_error(message);
    }
}

void contacts_panel::clear_feedback()
{
    feedback_->clear();
    feedback_->hide();
}

void contacts_panel::set_groups(QStringList const& groups) { friends_->set_groups(groups); }

void contacts_panel::set_presence(qint64 user, bool online, qint64 last_seen) { model_->set_presence(user, online, last_seen); }

std::optional<conversation_data> contacts_panel::find_room(qint64 id) const
{
    if (auto const* item = rooms_.conversation_at(rooms_.index_for_conversation(id)))
    {
        return *item;
    }
    return std::nullopt;
}

bool contacts_panel::eventFilter(QObject* object, QEvent* event)
{
    if (event->type() != QEvent::KeyPress)
    {
        return QObject::eventFilter(object, event);
    }
    auto const* key = static_cast<QKeyEvent*>(event);
    if (key->key() != Qt::Key_Return && key->key() != Qt::Key_Enter)
    {
        return QObject::eventFilter(object, event);
    }
    if (object == requests_button_ || object == accept_button_ || object == reject_button_ || object == cancel_button_)
    {
        static_cast<QAbstractButton*>(object)->click();
        return true;
    }
    if (object == add_users_view_)
    {
        select_add_user(add_users_view_->currentIndex());
        return true;
    }
    if (object == incoming_list_ || object == outgoing_list_)
    {
        if (auto* item = static_cast<QListWidget*>(object)->currentItem())
        {
            emit user_details_requested(item->data(Qt::UserRole).toLongLong(), item->data(Qt::UserRole + 1).toString());
        }
        return true;
    }
    return QObject::eventFilter(object, event);
}

void contacts_panel::group_menu(QPoint point, QString const& group)
{
    QMenu menu(dialog_);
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
        if (confirm_action(dialog_, QStringLiteral("删除分组"), QStringLiteral("该组好友将移回「我的好友」。"), QStringLiteral("删除")) &&
            connection_available_ && friends_->groups().contains(group))
        {
            emit friend_group_delete_requested(group);
        }
        return;
    }
    bool ok = false;
    auto name =
        prompt_text(dialog_, action->text(), QStringLiteral("分组名称（最多 32 个字符）"), action == rename ? group : QString{}, ok).trimmed();
    if (!ok || !connection_available_ || (action == rename && !friends_->groups().contains(group)))
    {
        return;
    }
    if (name.isEmpty() || name.toUcs4().size() > 32 || name == QStringLiteral("我的好友"))
    {
        show_status(QStringLiteral("请输入 1–32 个字符的自定义分组名称"));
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
    auto const current_remark = item->remark;
    QMenu menu(dialog_);
    auto* remark = menu.addAction(QStringLiteral("编辑备注"));
    auto* move = menu.addMenu(QStringLiteral("移动到分组"));
    for (auto const& name : friends_->groups())
    {
        auto* group = move->addAction(name.isEmpty() ? QStringLiteral("我的好友") : name);
        group->setData(name);
        group->setEnabled(item->group != name);
    }
    auto* action = menu.exec(view_->viewport()->mapToGlobal(point));
    if (!action || !connection_available_ || !is_contact(user))
    {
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
    auto value = prompt_text(dialog_, QStringLiteral("编辑备注"), QStringLiteral("备注（最多 32 个字符，留空恢复用户名）"), current_remark, ok);
    if (!ok || !connection_available_ || !is_contact(user))
    {
        return;
    }
    if (value.toUcs4().size() > 32)
    {
        show_status(QStringLiteral("好友备注最多 32 个字符"));
        return;
    }
    emit remark_requested(user, value);
}

void contacts_panel::setup_home()
{
    dialog_ = new QDialog(&host_);
    dialog_->setObjectName(QStringLiteral("contactsDialog"));
    dialog_->setWindowTitle(QStringLiteral("好友"));
    dialog_->setAccessibleName(QStringLiteral("好友"));
    dialog_->setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    dialog_->setWindowModality(Qt::WindowModal);
    dialog_->resize(460, 560);
    dialog_->setMinimumSize(390, 460);
    auto* contacts_layout = new QVBoxLayout(dialog_);
    contacts_layout->setContentsMargins(0, 0, 0, 0);
    contacts_layout->setSpacing(0);
    frame_dialog(*dialog_, false);
    pages_ = new QStackedWidget(dialog_);
    pages_->setObjectName(QStringLiteral("contactsPages"));
    auto* contacts_home = new QWidget(pages_);
    auto* contacts_home_layout = new QVBoxLayout(contacts_home);
    contacts_home_layout->setContentsMargins(0, 0, 0, 0);
    contacts_home_layout->setSpacing(0);
    pages_->addWidget(contacts_home);
    contacts_layout->addWidget(pages_, 1);
    feedback_ = new feedback_label(dialog_);
    feedback_->setObjectName(QStringLiteral("contactsRequestFeedback"));
    feedback_->setWordWrap(true);
    feedback_->hide();
    contacts_layout->addWidget(feedback_);
    connect(dialog_, &QDialog::finished, this, [this] { show_home(); });
    search_ = new QLineEdit(dialog_);
    search_->setObjectName(QStringLiteral("userSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索好友"));
    search_->setAccessibleName(QStringLiteral("搜索好友"));
    style_search_field(*search_);
    auto* contact_search_layout = new QHBoxLayout;
    contact_search_layout->setContentsMargins(16, 2, 16, 4);
    contact_search_layout->addWidget(search_, 1);
    add_button_ = new QToolButton(dialog_);
    add_button_->setObjectName(QStringLiteral("contactsAddButton"));
    add_button_->setAccessibleName(QStringLiteral("添加好友"));
    add_button_->setToolTip(QStringLiteral("添加好友"));
    add_button_->setFixedHeight(36);
    add_button_->setCursor(Qt::PointingHandCursor);
    add_button_->setIcon(svg_icon(u"user-plus", themed("text_secondary"), QSize(20, 20)));
    connect(add_button_, &QToolButton::clicked, this, [this] { show_add_dialog(); });
    contacts_home_layout->addLayout(contact_search_layout);
    auto* tabs = new QTabWidget(contacts_home);
    tabs->setObjectName(QStringLiteral("contactCategories"));
    auto* friends_page = new QWidget(tabs);
    auto* friends_layout = new QVBoxLayout(friends_page);
    friends_layout->setContentsMargins(0, 0, 0, 0);
    friends_layout->setSpacing(0);
    tabs->addTab(friends_page, QStringLiteral("好友"));
    contacts_home_layout->addWidget(tabs, 1);
    requests_button_ = new QPushButton(contacts_home);
    requests_button_->setAutoDefault(false);
    requests_button_->setObjectName(QStringLiteral("contactsRequestsButton"));
    requests_button_->setAccessibleName(QStringLiteral("好友申请"));
    requests_button_->setToolTip(QStringLiteral("查看收到和发出的好友申请"));
    requests_button_->setFixedHeight(56);
    requests_button_->setCursor(Qt::PointingHandCursor);
    auto* requests_entry_layout = new QHBoxLayout(requests_button_);
    requests_entry_layout->setContentsMargins(16, 4, 16, 4);
    requests_entry_layout->setSpacing(12);
    requests_icon_ = new QLabel(requests_button_);
    requests_icon_->setObjectName(QStringLiteral("contactsRequestsIcon"));
    requests_icon_->setFixedSize(40, 40);
    requests_icon_->setAlignment(Qt::AlignCenter);
    requests_icon_->setPixmap(svg_icon(u"user-plus", themed("text_secondary"), QSize(22, 22)).pixmap(22, 22));
    requests_entry_layout->addWidget(requests_icon_);
    auto* requests_entry_text = new QVBoxLayout;
    requests_entry_text->setContentsMargins(0, 0, 0, 0);
    requests_entry_text->setSpacing(3);
    auto* requests_entry_title = new QLabel(QStringLiteral("好友申请"), requests_button_);
    requests_entry_title->setObjectName(QStringLiteral("contactsRequestsTitle"));
    requests_entry_text->addWidget(requests_entry_title);
    requests_summary_ = new QLabel(requests_button_);
    requests_summary_->setObjectName(QStringLiteral("contactsRequestsSummary"));
    requests_entry_text->addWidget(requests_summary_);
    requests_entry_layout->addLayout(requests_entry_text, 1);
    requests_badge_ = new QLabel(requests_button_);
    requests_badge_->setObjectName(QStringLiteral("contactsRequestsBadge"));
    requests_badge_->setAlignment(Qt::AlignCenter);
    requests_entry_layout->addWidget(requests_badge_);
    requests_arrow_ = new QLabel(requests_button_);
    requests_arrow_->setFixedSize(16, 16);
    requests_arrow_->setPixmap(svg_icon(u"chevron-right", themed("text_secondary"), QSize(16, 16)).pixmap(16, 16));
    requests_entry_layout->addWidget(requests_arrow_);
    for (auto* label : requests_button_->findChildren<QLabel*>())
    {
        label->setAttribute(Qt::WA_TransparentForMouseEvents);
    }
    friends_layout->addWidget(requests_button_);
    connect(requests_button_, &QPushButton::clicked, this, [this] { show_requests(); });
    status_ = new QLabel(QStringLiteral("暂无好友"), dialog_);
    status_->setObjectName(QStringLiteral("contactsStatus"));
    status_->setContentsMargins(18, 8, 14, 8);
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
    view_ = new QListView(dialog_);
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
    auto* groups_page = new QWidget(tabs);
    auto* groups_layout = new QVBoxLayout(groups_page);
    groups_layout->setContentsMargins(0, 0, 0, 0);
    groups_layout->setSpacing(0);
    auto* groups = new QListWidget(groups_page);
    groups->setObjectName(QStringLiteral("joinedGroupsList"));
    groups->setContextMenuPolicy(Qt::CustomContextMenu);
    groups->setIconSize(QSize(34, 34));
    groups_layout->addWidget(groups, 1);
    auto* empty_groups = new empty_state(*groups->viewport(), QStringLiteral("groupsEmpty"));
    tabs->addTab(groups_page, QStringLiteral("群聊"));
    auto* pending = new QToolButton(groups_page);
    pending->setObjectName(QStringLiteral("groupApplicationsButton"));
    pending->setProperty("navigationTool", true);
    pending->setText(QStringLiteral("待处理入群申请"));
    pending->setPopupMode(QToolButton::InstantPopup);
    groups_layout->insertWidget(0, pending);
    auto* applications = new QMenu(pending);
    pending->setMenu(applications);
    connect(applications,
            &QMenu::aboutToShow,
            this,
            [this, applications]
            {
                applications->clear();
                for (auto const& room : rooms_.items())
                {
                    if (room.join_requests > 0)
                    {
                        applications->addAction(QStringLiteral("%1 (%2)").arg(room.username).arg(room.join_requests),
                                                this,
                                                [this, id = room.id]
                                                {
                                                    if (auto current = find_room(id); current && current->join_requests > 0)
                                                    {
                                                        dialog_->accept();
                                                        emit members_requested(id, current->username, true);
                                                    }
                                                });
                    }
                }
            });
    auto refresh_groups = [this, groups, empty_groups, pending]
    {
        groups->clear();
        pending->setVisible(std::ranges::any_of(rooms_.items(), [](auto const& room) { return room.join_requests > 0; }));
        auto const query = search_->text().trimmed();
        for (bool owned : {true, false})
        {
            QListWidgetItem* heading = nullptr;
            for (auto const& room : rooms_.items())
            {
                if (!room.group || (room.speech_role == chat::member_role::kOwner) != owned || !room.username.contains(query, Qt::CaseInsensitive))
                {
                    continue;
                }
                if (!heading)
                {
                    heading = new QListWidgetItem(owned ? QStringLiteral("我创建的群聊") : QStringLiteral("我加入的群聊"), groups);
                    heading->setFlags(Qt::NoItemFlags);
                }
                QString label = room.username + QStringLiteral("  ·  %1 人").arg(room.member_count);
                if (room.speech_role == chat::member_role::kAdmin)
                {
                    label += QStringLiteral(" · 管理员");
                }
                if (room.join_requests)
                {
                    label += QStringLiteral("  ·  %1 个入群申请").arg(room.join_requests);
                }
                auto* row = new QListWidgetItem(avatar_icon(room.username, 34, avatars_.image(room.avatar_key()), room.id), label, groups);
                row->setData(Qt::UserRole, room.id);
                row->setToolTip(label);
                row->setSizeHint(QSize(0, 46));
            }
        }
        empty_groups->set_message(groups->count()   ? QString{}
                                  : query.isEmpty() ? QStringLiteral("暂无群聊")
                                                    : QStringLiteral("未找到群聊"),
                                  query.isEmpty() ? u"groups" : u"search");
    };
    connect(tabs,
            &QTabWidget::currentChanged,
            this,
            [this, refresh_groups](int tab)
            {
                search_->setPlaceholderText(tab ? QStringLiteral("搜索群聊") : QStringLiteral("搜索好友"));
                refresh_groups();
            });
    connect(search_, &QLineEdit::textChanged, groups, refresh_groups);
    connect(&rooms_, &QAbstractItemModel::modelReset, groups, refresh_groups);
    connect(&avatars_,
            &avatar_cache::changed,
            groups,
            [groups, refresh_groups](qint64 key)
            {
                if (key < 0 && groups->isVisible())
                {
                    refresh_groups();
                }
            });
    auto open = [this](QListWidgetItem* row)
    {
        if (auto room = find_room(row->data(Qt::UserRole).toLongLong()))
        {
            dialog_->accept();
            emit conversation_requested(*room);
        }
    };
    connect(groups, &QListWidget::itemClicked, this, open);
    connect(groups, &QListWidget::itemActivated, this, open);
    connect(groups,
            &QWidget::customContextMenuRequested,
            this,
            [this, groups](QPoint pos)
            {
                auto* row = groups->itemAt(pos);
                if (!row)
                {
                    return;
                }
                auto const id = row->data(Qt::UserRole).toLongLong();
                if (!id)
                {
                    return;
                }
                QMenu menu(groups);
                auto* info = menu.addAction(QStringLiteral("群资料"));
                if (menu.exec(groups->viewport()->mapToGlobal(pos)) == info)
                {
                    if (auto room = find_room(id))
                    {
                        dialog_->accept();
                        emit members_requested(id, room->username, false);
                    }
                }
            });
    auto* group_create = new QPushButton(QStringLiteral("创建群聊"), contacts_home);
    auto* group_join = new QPushButton(QStringLiteral("加入群聊"), contacts_home);
    connect(group_create,
            &QPushButton::clicked,
            this,
            [this]
            {
                dialog_->accept();
                emit group_create_requested();
            });
    connect(group_join,
            &QPushButton::clicked,
            this,
            [this]
            {
                dialog_->accept();
                emit group_join_requested();
            });
    auto* footer_row = new QHBoxLayout;
    footer_row->setContentsMargins(16, 6, 16, 10);
    footer_row->addWidget(add_button_);
    add_button_->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    add_button_->setText(QStringLiteral("添加好友"));
    add_button_->setMinimumWidth(100);
    footer_row->addWidget(group_create);
    footer_row->addWidget(group_join);
    footer_row->addStretch();
    contacts_home_layout->addLayout(footer_row);
    for (auto* button : {group_create, group_join})
    {
        button->setFixedHeight(36);
    }
    auto update_page_actions = [this, tabs, group_create, group_join]
    {
        bool const friends = tabs->currentIndex() == 0;
        add_button_->setVisible(friends);
        group_create->setVisible(!friends);
        group_join->setVisible(!friends);
    };
    connect(tabs, &QTabWidget::currentChanged, this, update_page_actions);
    connect(pages_, &QStackedWidget::currentChanged, this, update_page_actions);
    update_page_actions();
    refresh_groups();
    connect(search_,
            &QLineEdit::returnPressed,
            this,
            [this]
            {
                if (!view_->isVisible() || friends_->rowCount() == 0)
                {
                    return;
                }
                auto index = view_->currentIndex();
                if (!index.isValid())
                {
                    index = friends_->index(friends_->rowCount() > 1 && !search_->text().isEmpty() ? 1 : 0, 0);
                }
                view_->setCurrentIndex(index);
                view_->setFocus();
            });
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
    add_dialog_ = new QDialog(&host_);
    add_dialog_->setObjectName(QStringLiteral("addContactDialog"));
    add_dialog_->setWindowTitle(QStringLiteral("添加好友"));
    add_dialog_->setAccessibleName(QStringLiteral("添加好友"));
    add_dialog_->setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    add_dialog_->setWindowModality(Qt::WindowModal);
    add_dialog_->setMinimumWidth(420);
    auto* add_contacts_layout = new QVBoxLayout(add_dialog_);
    add_contacts_layout->setContentsMargins(16, 4, 16, 16);
    add_contacts_layout->setSpacing(12);
    frame_dialog(*add_dialog_, false);
    add_search_ = new QLineEdit(add_dialog_);
    add_search_->setObjectName(QStringLiteral("userSearchEdit"));
    add_search_->setPlaceholderText(QStringLiteral("用户名或昵称"));
    add_search_->setAccessibleName(QStringLiteral("搜索用户"));
    style_search_field(*add_search_);
    auto* add_search_layout = new QHBoxLayout;
    add_search_layout->addWidget(add_search_, 1);
    add_search_button_ = new QPushButton(QStringLiteral("搜索"), add_dialog_);
    add_search_button_->setObjectName(QStringLiteral("addContactSearchButton"));
    add_search_button_->setProperty("primary", true);
    add_search_button_->setAutoDefault(false);
    add_search_button_->setEnabled(false);
    add_search_layout->addWidget(add_search_button_);
    add_contacts_layout->addLayout(add_search_layout);
    add_status_ = new QLabel(add_dialog_);
    add_status_->setTextFormat(Qt::PlainText);
    add_status_->setWordWrap(true);
    add_status_->setObjectName(QStringLiteral("addUsersStatus"));
    add_status_->hide();
    add_contacts_layout->addWidget(add_status_);

    add_users_ = new user_model(this, &avatars_);
    add_users_view_ = new QListView(add_dialog_);
    add_users_view_->setObjectName(QStringLiteral("userList"));
    add_users_view_->setAccessibleName(QStringLiteral("用户搜索结果"));
    add_users_view_->setModel(add_users_);
    auto* add_users_delegate = new user_delegate(add_users_view_,
                                                 [this](QModelIndex const& index)
                                                 {
                                                     auto const user = index.data(user_model::kIdRole).toLongLong();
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
                                                             return QStringLiteral("已发出申请，等待对方确认");
                                                         default:
                                                             return QString{};
                                                     }
                                                 });
    add_users_view_->setItemDelegate(add_users_delegate);
    add_users_view_->setSelectionMode(QAbstractItemView::SingleSelection);
    add_users_view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    add_users_view_->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    add_users_view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    add_users_view_->setMouseTracking(true);
    add_users_view_->verticalScrollBar()->setSingleStep(24);
    add_users_view_->hide();
    add_contacts_layout->addWidget(add_users_view_);
    connect(add_search_button_, &QPushButton::clicked, this, &contacts_panel::search_users);
    connect(add_search_, &QLineEdit::returnPressed, add_search_button_, &QPushButton::click);
    connect(add_search_,
            &QLineEdit::textChanged,
            this,
            [this]
            {
                ++add_request_;
                add_users_->set_users({});
                add_users_view_->hide();
                add_search_button_->setEnabled(connection_available_ && !add_search_->text().trimmed().isEmpty());
                set_add_status(connection_available_ ? QString{} : QStringLiteral("当前离线"));
            });
    connect(add_dialog_, &QDialog::finished, this, [this] { ++add_request_; });
    connect(add_users_delegate,
            &user_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            {
                if (auto const* item = add_users_->user_at(index))
                {
                    emit user_details_requested(item->id, item->username);
                }
            });
    connect(add_users_delegate,
            &user_delegate::body_clicked,
            this,
            [this](QModelIndex const& index)
            {
                add_users_view_->setCurrentIndex(index);
                select_add_user(index);
            });
    add_users_view_->installEventFilter(this);
}

void contacts_panel::setup_requests()
{
    auto* requests_page = new QWidget(pages_);
    auto* requests_layout = new QVBoxLayout(requests_page);
    requests_layout->setContentsMargins(0, 0, 0, 0);
    requests_layout->setSpacing(0);
    requests_status_ = new QLabel(requests_page);
    requests_status_->setObjectName(QStringLiteral("friendRequestsStatus"));
    requests_status_->setWordWrap(true);
    requests_status_->setContentsMargins(18, 8, 18, 8);
    requests_status_->hide();
    requests_layout->addWidget(requests_status_);
    auto make_request_group = [requests_page, requests_layout](QString name, QString accessible, QListWidget*& list, QLabel*& heading)
    {
        auto* group = new QWidget(requests_page);
        auto* group_layout = new QVBoxLayout(group);
        group_layout->setContentsMargins(0, 0, 0, 8);
        group_layout->setSpacing(0);
        heading = new QLabel(group);
        heading->setObjectName(QStringLiteral("friendRequestHeading"));
        auto* heading_layout = new QHBoxLayout;
        heading_layout->setContentsMargins(18, 12, 18, 8);
        heading_layout->addWidget(heading);
        group_layout->addLayout(heading_layout);
        list = new QListWidget(group);
        list->setObjectName(std::move(name));
        list->setAccessibleName(std::move(accessible));
        group_layout->addWidget(list, 1);
        requests_layout->addWidget(group, 1);
        return group_layout;
    };
    auto* incoming_layout =
        make_request_group(QStringLiteral("incomingFriendRequests"), QStringLiteral("收到的好友申请"), incoming_list_, incoming_title_);
    auto* outgoing_layout =
        make_request_group(QStringLiteral("outgoingFriendRequests"), QStringLiteral("发出的好友申请"), outgoing_list_, outgoing_title_);
    auto make_request_button = [](QVBoxLayout* group_layout, QString text, QString name)
    {
        auto* button = new QPushButton(std::move(text), group_layout->parentWidget());
        button->setAutoDefault(false);
        button->setObjectName(std::move(name));
        button->setAccessibleName(button->text());
        button->setMinimumHeight(36);
        button->setCursor(Qt::PointingHandCursor);
        return button;
    };
    accept_button_ = make_request_button(incoming_layout, QStringLiteral("接受"), QStringLiteral("friendRequestAcceptButton"));
    accept_button_->setProperty("primary", true);
    reject_button_ = make_request_button(incoming_layout, QStringLiteral("拒绝"), QStringLiteral("friendRequestRejectButton"));
    cancel_button_ = make_request_button(outgoing_layout, QStringLiteral("撤回申请"), QStringLiteral("friendRequestCancelButton"));
    auto* incoming_actions = new QHBoxLayout;
    incoming_actions->setContentsMargins(18, 8, 18, 0);
    incoming_actions->addStretch();
    incoming_actions->addWidget(reject_button_);
    incoming_actions->addWidget(accept_button_);
    incoming_layout->addLayout(incoming_actions);
    auto* outgoing_actions = new QHBoxLayout;
    outgoing_actions->setContentsMargins(18, 8, 18, 0);
    outgoing_actions->addStretch();
    outgoing_actions->addWidget(cancel_button_);
    outgoing_layout->addLayout(outgoing_actions);
    auto request_selected = [this](QListWidget* list, friend_action action)
    {
        if (auto* item = list->currentItem())
        {
            request_action(item->data(Qt::UserRole).toLongLong(), item->data(Qt::UserRole + 1).toString(), action);
        }
    };
    connect(accept_button_, &QPushButton::clicked, this, [request_selected, this] { request_selected(incoming_list_, friend_action::kAccept); });
    connect(reject_button_, &QPushButton::clicked, this, [request_selected, this] { request_selected(incoming_list_, friend_action::kReject); });
    connect(cancel_button_, &QPushButton::clicked, this, [request_selected, this] { request_selected(outgoing_list_, friend_action::kCancel); });
    requests_layout->addStretch();
    pages_->addWidget(requests_page);
    auto* back = new QShortcut(QKeySequence(Qt::Key_Escape), requests_page);
    back->setContext(Qt::WidgetWithChildrenShortcut);
    connect(back, &QShortcut::activated, this, &contacts_panel::show_home);
    for (auto* list : {incoming_list_, outgoing_list_})
    {
        auto* delegate = new user_delegate(list);
        list->setItemDelegate(delegate);
        connect(delegate,
                &user_delegate::avatar_clicked,
                this,
                [this](QModelIndex const& index)
                { emit user_details_requested(index.data(Qt::UserRole).toLongLong(), index.data(Qt::UserRole + 1).toString()); });
        connect(delegate,
                &user_delegate::body_clicked,
                this,
                [this, list](QModelIndex const& index)
                {
                    list->setCurrentRow(index.row());
                    emit user_details_requested(index.data(Qt::UserRole).toLongLong(), index.data(Qt::UserRole + 1).toString());
                });
        connect(list, &QListWidget::currentItemChanged, this, [this] { update_actions(); });
        list->setUniformItemSizes(true);
        list->setFrameShape(QFrame::NoFrame);
        list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
        list->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        list->setMouseTracking(true);
        list->installEventFilter(this);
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

void contacts_panel::set_search_results(QList<user_data> users, quint64 request)
{
    if (!add_dialog_->isVisible() || request != add_request_)
    {
        return;
    }
    add_users_->set_users(std::move(users));
    auto const count = add_users_->rowCount();
    add_users_view_->setFixedHeight(std::min(count, 6) * chat_theme::kUserRowHeight);
    add_users_view_->setVisible(count > 0);
    add_search_button_->setEnabled(true);
    set_add_status(count ? QString{} : QStringLiteral("未找到用户"));
}

void contacts_panel::set_search_error(QString message, quint64 request)
{
    if (!add_dialog_->isVisible() || request != add_request_)
    {
        return;
    }
    add_users_->set_users({});
    add_users_view_->hide();
    add_search_button_->setEnabled(true);
    set_add_status(std::move(message));
}

void contacts_panel::finish_action(qint64 user, QString error)
{
    auto const pending = pending_.take(user);
    emit action_finished(user, error);
    if (!error.isEmpty())
    {
        emit notice(error);
    }
    else if (!pending.second.isEmpty())
    {
        static constexpr char const* kDone[] = {
            "已向 %1 发送好友申请，等待对方验证", "已添加 %1 为好友", "已拒绝 %1 的好友申请", "已撤回给 %1 的好友申请"};
        emit notice(QString::fromUtf8(kDone[static_cast<int>(pending.first)]).arg(pending.second));
    }
    if (error.isEmpty() && incoming_.isEmpty() && outgoing_.isEmpty() && pending_.isEmpty() && pages_->currentIndex() == 1)
    {
        show_home();
    }
    update_actions();
    emit changed();
}

void contacts_panel::set_requests(QList<user_data> incoming, QList<user_data> outgoing, QString error)
{
    if (!error.isEmpty())
    {
        requests_status_->setText(error);
        requests_status_->show();
        return;
    }
    incoming_ = std::move(incoming);
    outgoing_ = std::move(outgoing);

    auto populate = [this](QListWidget* list, QList<user_data> const& users, QString const& hint)
    {
        auto const selected_user = list->currentItem() ? list->currentItem()->data(Qt::UserRole).toLongLong() : 0;
        auto const scroll_position = list->verticalScrollBar()->value();
        QSignalBlocker const blocked(list);
        list->clear();
        for (auto const& user : users)
        {
            avatars_.observe(user.id, user.avatar);
            auto* item = new QListWidgetItem(user.display_name(), list);
            item->setData(Qt::UserRole, user.id);
            item->setData(Qt::UserRole + 1, user.username);
            item->setData(Qt::StatusTipRole, hint);
            item->setData(Qt::DecorationRole, avatars_.image(user.id));
            item->setToolTip(user.username + QStringLiteral(" · ") + hint);
            if (user.id == selected_user)
            {
                list->setCurrentItem(item);
            }
        }
        list->setMaximumHeight(list->count() * chat_theme::kUserRowHeight);
        auto* group = list->parentWidget();
        group->setVisible(!users.isEmpty());
        group->setMaximumHeight(group->layout()->sizeHint().height());
        list->doItemsLayout();
        list->verticalScrollBar()->setValue(scroll_position);
    };
    populate(incoming_list_, incoming_, QStringLiteral("请求添加你为好友"));
    populate(outgoing_list_, outgoing_, QStringLiteral("等待对方确认"));
    incoming_title_->setText(QStringLiteral("收到的申请 · %1").arg(incoming_.size()));
    outgoing_title_->setText(QStringLiteral("发出的申请 · %1").arg(outgoing_.size()));
    auto const incoming_count = incoming_.size();
    auto const outgoing_count = outgoing_.size();
    auto const has_requests = incoming_count > 0 || outgoing_count > 0;
    requests_button_->setVisible(has_requests);
    requests_status_->setText(has_requests ? QString{} : QStringLiteral("暂无好友申请"));
    requests_status_->setAlignment(Qt::AlignCenter);
    requests_status_->setVisible(!has_requests);
    requests_badge_->setText(incoming_count > 99 ? QStringLiteral("99+") : QString::number(incoming_count));
    requests_badge_->setVisible(incoming_count > 0);
    requests_summary_->setText(incoming_count > 0   ? outgoing_count > 0
                                                          ? QStringLiteral("%1 条待处理 · %2 条已发送").arg(incoming_count).arg(outgoing_count)
                                                          : QStringLiteral("%1 条待处理").arg(incoming_count)
                                 : outgoing_count > 0 ? QStringLiteral("%1 条已发送，等待确认").arg(outgoing_count)
                                                    : QStringLiteral("查看收到和已发送的申请"));
    requests_button_->setAccessibleDescription(requests_summary_->text());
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
        if (request.id == user)
        {
            return chat::friendship_state::kIncomingPending;
        }
    }
    for (auto const& request : outgoing_)
    {
        if (request.id == user)
        {
            return chat::friendship_state::kOutgoingPending;
        }
    }
    return chat::friendship_state::kNone;
}

void contacts_panel::show_home()
{
    pages_->setCurrentIndex(0);
    dialog_->setWindowTitle(QStringLiteral("好友"));
    if (dialog_->isVisible())
    {
        search_->setFocus();
    }
}

void contacts_panel::show_requests()
{
    pages_->setCurrentIndex(1);
    dialog_->setWindowTitle(QStringLiteral("好友申请"));
    dialog_->setFocus(Qt::OtherFocusReason);
}

void contacts_panel::show()
{
    if (dialog_->isVisible())
    {
        dialog_->raise();
        dialog_->activateWindow();
        return;
    }
    show_home();
    search_->clear();
    dialog_->open();
    search_->setFocus();
}

void contacts_panel::show_add_dialog()
{
    if (add_dialog_->isVisible())
    {
        add_dialog_->raise();
        add_dialog_->activateWindow();
        return;
    }
    add_dialog_->setParent(dialog_->isVisible() ? dialog_ : &host_, Qt::Dialog | Qt::FramelessWindowHint);
    add_dialog_->setWindowModality(Qt::WindowModal);
    add_search_->clear();
    add_users_->set_users({});
    add_users_view_->hide();
    set_add_status(connection_available_ ? QString{} : QStringLiteral("当前离线"));
    add_dialog_->open();
    add_search_->setFocus();
}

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
    empty_->set_message(empty ? text : QString{},
                        text == QStringLiteral("暂无好友")     ? u"contacts"
                        : text == QStringLiteral("未找到好友") ? u"search"
                                                               : QStringView{});
    status_->setVisible(!text.isEmpty() && !empty);
}

void contacts_panel::set_add_status(QString message)
{
    add_status_->setText(std::move(message));
    add_status_->setVisible(!add_status_->text().isEmpty());
    add_dialog_->adjustSize();
}

void contacts_panel::search_users()
{
    if (!add_search_button_->isEnabled())
    {
        return;
    }
    add_search_button_->setEnabled(false);
    add_users_->set_users({});
    add_users_view_->hide();
    set_add_status(QStringLiteral("正在搜索…"));
    emit user_search_requested(add_search_->text().trimmed(), ++add_request_);
}

void contacts_panel::select_friend(QModelIndex const& index)
{
    if (index.data(friend_list_model::kHeaderRole).toBool())
    {
        friends_->toggle(index);
        return;
    }
    if (!dialog_->isVisible() || !connection_available_)
    {
        return;
    }
    auto const* item = model_->user_at(friends_->source_index(index));
    if (!item || !is_contact(item->id))
    {
        return;
    }
    auto const user = item->id;
    auto const username = item->username;
    dialog_->accept();
    emit chat_requested(user, username);
}

void contacts_panel::update_actions()
{
    add_users_view_->viewport()->update();
    auto enabled = [this](QListWidget* list)
    {
        auto const* item = list->currentItem();
        return connection_available_ && item && !pending_.contains(item->data(Qt::UserRole).toLongLong());
    };
    accept_button_->setEnabled(enabled(incoming_list_));
    reject_button_->setEnabled(enabled(incoming_list_));
    cancel_button_->setEnabled(enabled(outgoing_list_));
}

void contacts_panel::request_action(qint64 user, QString const& username, friend_action action)
{
    if (!connection_available_ || user <= 0 || pending_.contains(user))
    {
        return;
    }
    auto const required = action == friend_action::kAdd      ? chat::friendship_state::kNone
                          : action == friend_action::kCancel ? chat::friendship_state::kOutgoingPending
                                                             : chat::friendship_state::kIncomingPending;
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
        case friend_action::kCancel:
            emit cancel_requested(user);
            break;
    }
    update_actions();
    emit changed();
}

void contacts_panel::select_add_user(QModelIndex const& index)
{
    if (!add_dialog_->isVisible() || !connection_available_)
    {
        return;
    }

    auto const* item = add_users_->user_at(index);
    if (!item)
    {
        return;
    }

    emit user_details_requested(item->id, item->username);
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
