#include "chat_header.hpp"

#include <QAction>
#include <QHBoxLayout>
#include <QPushButton>
#include <QToolButton>
#include <QVBoxLayout>

#include "emoji_text.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

chat_header::chat_header(QAction* search_action, QWidget* parent) : QFrame(parent)
{
    setObjectName(QStringLiteral("chatHeader"));
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(chat_theme::kMessageSideMargin, 7, 16, 7);
    layout->setSpacing(8);

    title_ = new QPushButton(this);
    title_->setObjectName(QStringLiteral("chatHeaderButton"));
    title_->setFlat(true);
    title_->setFocusPolicy(Qt::TabFocus);
    title_->setEnabled(false);
    title_->setFixedSize(42, 42);
    title_->setCursor(Qt::PointingHandCursor);
    title_->setIconSize(QSize(38, 38));
    layout->addWidget(title_);
    auto* text_layout = new QVBoxLayout;
    text_layout->setSpacing(0);
    name_ = new emoji_label(this);
    name_->setObjectName(QStringLiteral("chatHeaderName"));
    name_->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    text_layout->addWidget(name_);
    status_ = new emoji_label(this);
    status_->setObjectName(QStringLiteral("chatHeaderStatus"));
    status_->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    text_layout->addWidget(status_);
    layout->addLayout(text_layout, 1);
    layout->setAlignment(text_layout, Qt::AlignVCenter);

    auto* search = new QToolButton(this);
    search->setDefaultAction(search_action);
    search->setObjectName(QStringLiteral("searchChatButton"));
    search->setProperty("navigationTool", true);
    search->setToolTip(QStringLiteral("当前会话搜索 (Ctrl+F)"));
    auto search_icon = [search_action] { search_action->setIcon(svg_icon(u"search", themed("text"), chat_theme::kToolbarIcon)); };
    search_icon();
    connect(&theme_manager::instance(), &theme_manager::changed, search, search_icon);
    search->setFixedSize(40, 40);
    search->setIconSize(chat_theme::kToolbarIcon);
    layout->addWidget(search);

    connect(title_, &QPushButton::clicked, this, &chat_header::title_clicked);
}

void chat_header::show_conversation(QString const& name, QIcon const& icon)
{
    name_->setText(name);
    name_->setToolTip(name);
    title_->setAccessibleName(name);
    title_->setToolTip(name);
    title_->setIcon(icon);
    title_->setEnabled(true);
}

void chat_header::set_status(QString const& text)
{
    status_->setText(text);
    status_->setVisible(!text.isEmpty());
}
