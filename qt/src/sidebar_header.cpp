#include "sidebar_header.hpp"

#include <algorithm>

#include <QAction>
#include <QEvent>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLineEdit>
#include <QMenu>
#include <QToolButton>

#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{

QIcon create_menu_icon(QStringView name)
{
    return svg_icon(name, themed("text"), {chat_theme::metrics().icon.menu, chat_theme::metrics().icon.menu});
}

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

    menu_button_ = new QToolButton(this);
    menu_button_->setObjectName(QStringLiteral("mainMenuButton"));
    menu_button_->setProperty("navigationTool", true);
    menu_button_->setAccessibleName(QStringLiteral("主菜单"));
    menu_button_->setToolTip(QStringLiteral("主菜单"));
    menu_button_->setCursor(Qt::PointingHandCursor);
    menu_button_->installEventFilter(this);
    connect(menu_button_, &QToolButton::clicked, this, &sidebar_header::menu_requested);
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
    add_button_->setToolTip(QStringLiteral("创建或添加"));
    add_button_->setPopupMode(QToolButton::InstantPopup);
    auto* add_menu = new QMenu(add_button_);
    style_menu_icons(*add_menu, chat_theme::metrics().icon.menu);
    add_button_->setMenu(add_menu);
    create_group_ =
        add_action(*add_menu, QStringLiteral("创建群聊"), QStringLiteral("createGroupAction"), this, &sidebar_header::create_group_requested);
    add_friend_ = add_action(*add_menu, QStringLiteral("添加好友"), QStringLiteral("addFriendAction"), this, &sidebar_header::add_friend_requested);
    join_group_ = add_action(*add_menu, QStringLiteral("加入群聊"), QStringLiteral("joinGroupAction"), this, &sidebar_header::join_group_requested);
    channels_ = add_action(*add_menu, QStringLiteral("发现与创建频道"), QStringLiteral("channelsAction"), this, &sidebar_header::channels_requested);
    layout->addWidget(add_button_);

    refresh_theme();
}

QMenu* sidebar_header::add_menu() const { return add_button_->menu(); }

void sidebar_header::set_online(bool online)
{
    for (auto* action : {create_group_, add_friend_, join_group_, channels_})
    {
        action->setEnabled(online);
    }
}

void sidebar_header::refresh_theme()
{
    auto const& sizes = chat_theme::metrics();
    setFixedHeight(sizes.sidebar.header_height());
    layout()->setContentsMargins(sizes.sidebar.header_margins);
    layout()->setSpacing(sizes.sidebar.header_spacing);
    menu_button_->setFixedSize(sizes.sidebar.menu_button, sizes.sidebar.menu_button);
    add_button_->setFixedSize(sizes.sidebar.add_button, sizes.sidebar.add_button);
    for (auto* button : {menu_button_, add_button_})
    {
        button->setIconSize(sizes.icon.toolbar_size());
    }
    menu_button_->setIcon(svg_icon(u"menu", themed("navigation_icon"), chat_theme::metrics().icon.toolbar_size()));
    add_button_->setIcon(svg_icon(u"plus", themed("navigation_icon"), chat_theme::metrics().icon.toolbar_size()));
    create_group_->setIcon(create_menu_icon(u"groups"));
    add_friend_->setIcon(create_menu_icon(u"user-plus"));
    channels_->setIcon(create_menu_icon(u"search"));
    join_group_->setIcon(create_menu_icon(u"groups"));
}

bool sidebar_header::eventFilter(QObject* object, QEvent* event)
{
    if (object == menu_button_ && event->type() == QEvent::KeyPress)
    {
        auto const key = static_cast<QKeyEvent*>(event)->key();
        if (key == Qt::Key_Return || key == Qt::Key_Enter)
        {
            menu_button_->click();
            return true;
        }
    }
    return QFrame::eventFilter(object, event);
}
