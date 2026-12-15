#include "sidebar_page_bar.hpp"

#include <QHBoxLayout>
#include <QLabel>
#include <QToolButton>

#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

sidebar_page_bar::sidebar_page_bar(QString const& title, QWidget* parent) : QFrame(parent)
{
    setObjectName(QStringLiteral("sidebarPageBar"));
    layout_ = new QHBoxLayout(this);
    layout_->setContentsMargins(8, 9, 12, 9);
    layout_->setSpacing(6);
    back_ = new QToolButton(this);
    back_->setObjectName(QStringLiteral("sidebarPageBack"));
    back_->setProperty("navigationTool", true);
    back_->setAccessibleName(QStringLiteral("返回"));
    back_->setToolTip(back_->accessibleName());
    back_->setFixedSize(36, 36);
    back_->setIconSize(chat_theme::kActionIcon);
    back_->setCursor(Qt::PointingHandCursor);
    layout_->addWidget(back_);
    title_ = new QLabel(title, this);
    title_->setObjectName(QStringLiteral("sidebarPageTitle"));
    layout_->addWidget(title_, 1);
    connect(back_, &QToolButton::clicked, this, &sidebar_page_bar::back_requested);
    refresh_theme();
}

void sidebar_page_bar::set_title(QString const& title) { title_->setText(title); }

void sidebar_page_bar::add_action(QToolButton* button)
{
    button->setParent(this);
    button->setProperty("navigationTool", true);
    button->setFixedSize(36, 36);
    button->setIconSize(chat_theme::kActionIcon);
    button->setCursor(Qt::PointingHandCursor);
    layout_->addWidget(button);
}

void sidebar_page_bar::refresh_theme() { back_->setIcon(svg_icon(u"back", themed("text_secondary"), chat_theme::kActionIcon)); }
