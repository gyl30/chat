#include "dialog_intro.hpp"

#include <QLabel>
#include <QStyle>
#include <QVBoxLayout>

#include "icons.hpp"
#include "theme_manager.hpp"

namespace
{
constexpr int kIconCircle = 56;
constexpr int kIconSize = 28;
}

dialog_intro::dialog_intro(QStringView icon, QString text, QString hint, QWidget* parent)
    : QWidget(parent), icon_name_(icon.toString()), text_(std::move(text)), hint_(std::move(hint))
{
    setObjectName(QStringLiteral("dialogIntro"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 12, 0, 12);
    layout->setSpacing(6);
    icon_ = new QLabel(this);
    icon_->setObjectName(QStringLiteral("dialogIntroIcon"));
    icon_->setFixedSize(kIconCircle, kIconCircle);
    icon_->setAlignment(Qt::AlignCenter);
    layout->addWidget(icon_, 0, Qt::AlignHCenter);
    layout->addSpacing(6);
    message_ = new QLabel(this);
    message_->setObjectName(QStringLiteral("dialogIntroText"));
    message_->setAlignment(Qt::AlignCenter);
    message_->setWordWrap(true);
    message_->setTextFormat(Qt::PlainText);
    layout->addWidget(message_);
    detail_ = new QLabel(this);
    detail_->setObjectName(QStringLiteral("dialogIntroHint"));
    detail_->setAlignment(Qt::AlignCenter);
    detail_->setWordWrap(true);
    detail_->setTextFormat(Qt::PlainText);
    layout->addWidget(detail_);
    connect(&theme_manager::instance(), &theme_manager::changed, this, &dialog_intro::refresh_icon);
    refresh_icon();
    reset();
}

void dialog_intro::set_message(QString text, QString hint, bool error)
{
    message_->setText(text);
    message_->setAccessibleName(text);
    detail_->setText(hint);
    detail_->setVisible(!hint.isEmpty());
    message_->setProperty("error", error);
    message_->style()->unpolish(message_);
    message_->style()->polish(message_);
}

void dialog_intro::reset() { set_message(text_, hint_); }

QString dialog_intro::text() const { return message_->text(); }

void dialog_intro::refresh_icon() { icon_->setPixmap(svg_icon(icon_name_, themed("accent"), {kIconSize, kIconSize}).pixmap(kIconSize, kIconSize)); }
