#include "title_bar.hpp"
#include "theme_manager.hpp"

#include <QEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QMouseEvent>
#include <QToolButton>
#include <QWindow>

#include "icons.hpp"
#include "theme.hpp"

namespace
{

QToolButton* make_button(QWidget* parent, QString const& name, QString const& accessible_name)
{
    auto* button = new QToolButton(parent);
    button->setObjectName(name);
    button->setAccessibleName(accessible_name);
    button->setToolTip(accessible_name);
    button->setToolButtonStyle(Qt::ToolButtonIconOnly);
    button->setFocusPolicy(Qt::NoFocus);
    return button;
}

}

title_bar::title_bar(QWidget* parent) : QWidget(parent)
{
    setObjectName(QStringLiteral("windowTitleBar"));
    setAttribute(Qt::WA_StyledBackground);
    auto* layout = new QHBoxLayout(this);
    layout->setSpacing(0);
    title_ = new QLabel(this);
    title_->setObjectName(QStringLiteral("windowTitleLabel"));
    add_title(*layout, *title_);
    minimize_ = make_button(this, QStringLiteral("windowMinimizeButton"), QStringLiteral("最小化"));
    maximize_ = make_button(this, QStringLiteral("windowMaximizeButton"), QStringLiteral("最大化"));
    close_ = make_button(this, QStringLiteral("windowCloseButton"), QStringLiteral("关闭"));
    layout->addWidget(minimize_);
    layout->addWidget(maximize_);
    layout->addWidget(close_);
    connect(minimize_, &QToolButton::clicked, this, [this] { window()->showMinimized(); });
    connect(maximize_, &QToolButton::clicked, this, [this] { toggle_maximized(); });
    connect(close_, &QToolButton::clicked, this, [this] { window()->close(); });
    if (parent)
    {
        parent->window()->installEventFilter(this);
    }
    refresh_theme();
}

void title_bar::add_tool_button(QToolButton* button)
{
    button->setParent(this);
    auto* row = static_cast<QHBoxLayout*>(layout());
    row->insertWidget(chat_theme::metrics().title_bar.controls_left ? row->count() : row->indexOf(minimize_), button);
    refresh_theme();
}

void title_bar::refresh_theme()
{
    auto const& sizes = chat_theme::metrics().title_bar;
    auto& row = *static_cast<QHBoxLayout*>(layout());
    row.removeWidget(minimize_);
    row.removeWidget(maximize_);
    arrange_title_row(row, *title_, *close_, QSizePolicy::Preferred);
    auto const controls = sizes.controls_left ? row.indexOf(close_) + 1 : sizes.close_left ? row.count() : row.indexOf(close_);
    row.insertWidget(controls, minimize_);
    row.insertWidget(controls + 1, maximize_);
    setFixedHeight(sizes.height);
    layout()->setContentsMargins(sizes.margins);
    title_->setText(window()->windowTitle());
    title_->setVisible(sizes.show_title);
    for (auto* button : {minimize_, maximize_, close_})
    {
        button->setIconSize(QSize(sizes.icon, sizes.icon));
    }
    for (auto* button : findChildren<QToolButton*>(Qt::FindDirectChildrenOnly))
    {
        button->setFixedSize(sizes.button_width, sizes.height);
    }
    auto const icon_color = themed("title_bar_icon");
    minimize_->setIcon(svg_icon(u"window-minimize", icon_color, QSize(sizes.icon, sizes.icon)));
    close_->setIcon(svg_icon(u"close", icon_color, QSize(sizes.icon, sizes.icon)));
    update_maximize_button();
}

void title_bar::set_maximizable(bool maximizable) { maximize_->setVisible(maximizable); }

void title_bar::mousePressEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton && window()->windowHandle() && !window()->isMaximized())
    {
        window()->windowHandle()->startSystemMove();
        event->accept();
        return;
    }
    QWidget::mousePressEvent(event);
}

void title_bar::mouseDoubleClickEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton && maximize_->isVisible())
    {
        toggle_maximized();
        event->accept();
        return;
    }
    QWidget::mouseDoubleClickEvent(event);
}

bool title_bar::eventFilter(QObject* object, QEvent* event)
{
    if (object == window() && event->type() == QEvent::WindowStateChange)
    {
        update_maximize_button();
    }
    if (object == window() && event->type() == QEvent::WindowTitleChange)
    {
        title_->setText(window()->windowTitle());
    }
    return QWidget::eventFilter(object, event);
}

void title_bar::toggle_maximized()
{
    if (window()->isMaximized())
    {
        window()->showNormal();
    }
    else
    {
        window()->showMaximized();
    }
}

void title_bar::update_maximize_button()
{
    auto const maximized = window()->isMaximized();
    auto const icon = chat_theme::metrics().title_bar.icon;
    maximize_->setIcon(svg_icon(maximized ? u"window-restore" : u"window-maximize", themed("title_bar_icon"), QSize(icon, icon)));
    auto const name = maximized ? QStringLiteral("还原") : QStringLiteral("最大化");
    maximize_->setAccessibleName(name);
    maximize_->setToolTip(name);
}
