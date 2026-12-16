#include "list_dialog.hpp"

#include <algorithm>

#include <QHBoxLayout>
#include <QPushButton>
#include <QVBoxLayout>

#include "theme.hpp"

namespace
{
constexpr int kWidth = 420;
constexpr int kMinimumHeight = 360;
constexpr int kMaximumHeight = 640;
constexpr int kWindowMargin = 96;
}

list_dialog::list_dialog(QString const& title, QString const& name, QWidget& host) : QDialog(&host), host_(host)
{
    setObjectName(name);
    setWindowTitle(title);
    setAccessibleName(title);
    setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 8);
    layout->setSpacing(0);
    frame_dialog(*this, false);
    auto* footer = new QWidget(this);
    footer->setObjectName(QStringLiteral("listDialogFooter"));
    footer_ = new QHBoxLayout(footer);
    footer_->setContentsMargins(12, 8, 12, 0);
    footer_->setSpacing(4);
    footer->hide();
    layout->addWidget(footer);
}

void list_dialog::set_content(QWidget& content) { static_cast<QVBoxLayout*>(layout())->insertWidget(0, &content, 1); }

QPushButton* list_dialog::add_button(QString const& text, QString const& name)
{
    auto* button = new QPushButton(text, footer_->parentWidget());
    button->setObjectName(name);
    button->setProperty("dialogFooterButton", true);
    button->setAccessibleName(text);
    button->setAutoDefault(false);
    button->setCursor(Qt::PointingHandCursor);
    auto const first = footer_->isEmpty();
    footer_->parentWidget()->show();
    footer_->addWidget(button);
    if (first)
    {
        footer_->addStretch();
    }
    return button;
}

void list_dialog::present()
{
    if (isVisible())
    {
        raise();
        activateWindow();
        return;
    }
    auto const available = host_.window()->height() - kWindowMargin;
    setFixedSize(kWidth, std::clamp(available, kMinimumHeight, kMaximumHeight));
    open();
}
