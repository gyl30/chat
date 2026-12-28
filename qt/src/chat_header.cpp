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

    title_ = new QPushButton(this);
    title_->setObjectName(QStringLiteral("chatHeaderButton"));
    title_->setToolTip(QStringLiteral("查看资料"));
    title_->setFlat(true);
    title_->setFocusPolicy(Qt::TabFocus);
    title_->setEnabled(false);
    title_->setCursor(Qt::PointingHandCursor);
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

    search_action_ = search_action;
    search_ = new QToolButton(this);
    search_->setDefaultAction(search_action);
    search_->setObjectName(QStringLiteral("searchChatButton"));
    search_->setAccessibleName(search_action->text());
    search_->setProperty("navigationTool", true);
    layout->addWidget(search_);

    connect(title_, &QPushButton::clicked, this, &chat_header::title_clicked);
    refresh_theme();
}

void chat_header::refresh_theme()
{
    auto const& sizes = chat_theme::metrics();
    layout()->setContentsMargins(sizes.message.side_margin, 0, 16, 0);
    layout()->setSpacing(sizes.chat.header_spacing);
    title_->setFixedSize(sizes.chat.title_button, sizes.chat.title_button);
    title_->setIconSize(QSize(sizes.chat.title_icon, sizes.chat.title_icon));
    search_->setFixedSize(sizes.chat.search_button, sizes.chat.search_button);
    search_->setIconSize(sizes.icon.toolbar_size());
    search_action_->setIcon(svg_icon(u"search", themed("toolbar_icon"), sizes.icon.toolbar_size()));
}

void chat_header::show_conversation(QString const& name, QIcon const& icon)
{
    name_->setText(name);
    title_->setAccessibleName(name);
    title_->setIcon(icon);
    title_->setEnabled(true);
}

void chat_header::set_status(QString const& text)
{
    status_->setText(text);
    status_->setVisible(!text.isEmpty());
}
