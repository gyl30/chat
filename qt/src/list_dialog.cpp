#include "list_dialog.hpp"

#include <QHBoxLayout>
#include <QPushButton>
#include <QVBoxLayout>

#include "theme.hpp"

list_dialog::list_dialog(QString const& title, QString const& name, QWidget& host) : QDialog(&host), host_(host)
{
    setObjectName(name);
    setWindowTitle(title);
    setAccessibleName(title);
    setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    setWindowModality(Qt::WindowModal);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().dialog.list_margins);
    layout->setSpacing(0);
    frame_dialog(*this, false);
    auto* footer = new QWidget(this);
    footer->setObjectName(QStringLiteral("listDialogFooter"));
    footer_ = new QHBoxLayout(footer);
    footer_->setContentsMargins(chat_theme::metrics().dialog.list_footer_margins);
    footer_->setSpacing(chat_theme::metrics().dialog.list_footer_spacing);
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
    setFixedSize(chat_theme::metrics().dialog.narrow_width, list_dialog_height(host_));
    open();
}
