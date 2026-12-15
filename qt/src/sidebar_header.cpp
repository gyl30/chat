#include "sidebar_header.hpp"

#include <algorithm>

#include <QAction>
#include <QEvent>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QLineEdit>
#include <QMenu>
#include <QToolButton>

#include "avatar.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{

QIcon navigation_menu_icon(QStringView name)
{
    constexpr int kCanvas = chat_theme::kMenuAvatarSize;
    constexpr int kInset = (kCanvas - chat_theme::kMenuIconSize) / 2;
    return svg_icon(name, themed("text"), QSize(kCanvas, kCanvas), kInset);
}

QIcon create_menu_icon(QStringView name) { return svg_icon(name, themed("text"), {chat_theme::kMenuIconSize, chat_theme::kMenuIconSize}); }

QAction* add_action(QMenu& menu, QString const& text, QString const& name, sidebar_header* receiver, void (sidebar_header::*signal)())
{
    auto* action = menu.addAction(text);
    action->setObjectName(name);
    QObject::connect(action, &QAction::triggered, receiver, signal);
    return action;
}

}

sidebar_header::sidebar_header(QWidget* parent) : QFrame(parent)
{
    setObjectName(QStringLiteral("conversationHeader"));
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(12, 9, 13, 9);
    layout->setSpacing(8);

    menu_button_ = new QToolButton(this);
    menu_button_->setObjectName(QStringLiteral("mainMenuButton"));
    menu_button_->setProperty("navigationTool", true);
    menu_button_->setAccessibleName(QStringLiteral("主菜单"));
    menu_button_->setToolTip(QStringLiteral("主菜单"));
    menu_button_->setIconSize(chat_theme::kToolbarIcon);
    menu_button_->setFixedSize(40, 40);
    menu_button_->setCursor(Qt::PointingHandCursor);
    menu_button_->setPopupMode(QToolButton::InstantPopup);
    menu_button_->installEventFilter(this);
    auto* main_menu = new QMenu(menu_button_);
    main_menu->setObjectName(QStringLiteral("mainNavigationMenu"));
    main_menu->setAccessibleName(QStringLiteral("主菜单"));
    style_menu_icons(*main_menu, chat_theme::kMenuAvatarSize);
    contacts_ = add_action(*main_menu, QStringLiteral("好友"), QStringLiteral("showContactsAction"), this, &sidebar_header::contacts_requested);
    groups_ = add_action(*main_menu, QStringLiteral("群聊"), QStringLiteral("showGroupsAction"), this, &sidebar_header::groups_requested);
    main_menu->addSeparator();
    profile_ = add_action(*main_menu, QStringLiteral("我的资料"), QStringLiteral("selfProfileAction"), this, &sidebar_header::profile_requested);
    settings_ = add_action(*main_menu, QStringLiteral("设置"), QStringLiteral("showSettingsAction"), this, &sidebar_header::settings_requested);
    settings_->setToolTip(QStringLiteral("设置"));
    menu_button_->setMenu(main_menu);
    badge_ = new QLabel(menu_button_);
    badge_->setObjectName(QStringLiteral("mainMenuBadge"));
    badge_->setAlignment(Qt::AlignCenter);
    badge_->setAttribute(Qt::WA_TransparentForMouseEvents);
    badge_->hide();
    layout->addWidget(menu_button_);

    search_ = new QLineEdit(this);
    search_->setObjectName(QStringLiteral("conversationSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索"));
    search_->setAccessibleName(QStringLiteral("搜索聊天"));
    style_search_field(*search_);
    layout->addWidget(search_, 1);

    add_button_ = new QToolButton(this);
    add_button_->setObjectName(QStringLiteral("sidebarAddButton"));
    add_button_->setProperty("navigationTool", true);
    add_button_->setAccessibleName(QStringLiteral("创建或添加"));
    add_button_->setToolTip(add_button_->accessibleName());
    add_button_->setFixedSize(36, 36);
    add_button_->setIconSize(chat_theme::kToolbarIcon);
    add_button_->setPopupMode(QToolButton::InstantPopup);
    auto* add_menu = new QMenu(add_button_);
    style_menu_icons(*add_menu, chat_theme::kMenuIconSize);
    add_button_->setMenu(add_menu);
    create_group_ =
        add_action(*add_menu, QStringLiteral("创建群聊"), QStringLiteral("createGroupAction"), this, &sidebar_header::create_group_requested);
    add_friend_ = add_action(*add_menu, QStringLiteral("添加好友"), QStringLiteral("addFriendAction"), this, &sidebar_header::add_friend_requested);
    join_group_ = add_action(*add_menu, QStringLiteral("加入群聊"), QStringLiteral("joinGroupAction"), this, &sidebar_header::join_group_requested);
    layout->addWidget(add_button_);

    refresh_theme();
}

QList<QMenu*> sidebar_header::menus() const { return {menu_button_->menu(), add_button_->menu()}; }

void sidebar_header::set_account(QString const& username, QPixmap const& avatar, bool signed_in)
{
    profile_->setIcon(avatar_icon(username, chat_theme::kMenuAvatarSize, avatar));
    profile_->setEnabled(signed_in);
}

void sidebar_header::set_pending(quint64 unread, qint64 friend_requests, qint64 join_requests)
{
    contacts_->setText(friend_requests > 0 ? QStringLiteral("好友 · %1 个待处理申请").arg(friend_requests) : QStringLiteral("好友"));
    groups_->setText(join_requests > 0 ? QStringLiteral("群聊 · %1 个入群申请").arg(join_requests) : QStringLiteral("群聊"));
    auto const requests = friend_requests + join_requests;
    badge_->setText(requests > 99 ? QStringLiteral("99+") : QString::number(requests));
    badge_->setVisible(requests > 0);
    auto const width = std::max(16, badge_->sizeHint().width());
    badge_->setGeometry(menu_button_->width() - width, 0, width, 16);
    auto const description = QStringLiteral("主菜单 · %1 条未读消息 · %2 个待处理申请").arg(unread).arg(requests);
    menu_button_->setToolTip(description);
    menu_button_->setAccessibleDescription(description);
}

void sidebar_header::set_online(bool online)
{
    for (auto* action : {create_group_, add_friend_, join_group_})
    {
        action->setEnabled(online);
    }
}

void sidebar_header::refresh_theme()
{
    menu_button_->setIcon(svg_icon(u"menu", themed("text_secondary"), chat_theme::kToolbarIcon));
    add_button_->setIcon(svg_icon(u"plus", themed("text_secondary"), chat_theme::kToolbarIcon));
    contacts_->setIcon(navigation_menu_icon(u"contacts"));
    groups_->setIcon(navigation_menu_icon(u"groups"));
    settings_->setIcon(navigation_menu_icon(u"settings"));
    create_group_->setIcon(create_menu_icon(u"groups"));
    add_friend_->setIcon(create_menu_icon(u"user-plus"));
    join_group_->setIcon(create_menu_icon(u"groups"));
}

bool sidebar_header::eventFilter(QObject* object, QEvent* event)
{
    if (object == menu_button_ && event->type() == QEvent::KeyPress)
    {
        auto const key = static_cast<QKeyEvent*>(event)->key();
        if (key == Qt::Key_Return || key == Qt::Key_Enter)
        {
            menu_button_->showMenu();
            return true;
        }
    }
    return QFrame::eventFilter(object, event);
}
