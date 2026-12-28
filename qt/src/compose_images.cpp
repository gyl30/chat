#include "compose_images.hpp"

#include <utility>

#include <QHBoxLayout>
#include <QLabel>
#include <QPixmap>
#include <QToolButton>

#include "icons.hpp"
#include "theme_manager.hpp"

namespace
{


QPixmap thumbnail(QImage const& image, qreal ratio)
{
    auto const side = qRound(chat_theme::metrics().compose.thumbnail * ratio);
    auto scaled = image.scaled(side, side, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
    auto pixmap = QPixmap::fromImage(scaled.copy((scaled.width() - side) / 2, (scaled.height() - side) / 2, side, side));
    pixmap.setDevicePixelRatio(ratio);
    return pixmap;
}

}

compose_images::compose_images(QWidget* parent) : QWidget(parent)
{
    setObjectName(QStringLiteral("composeImages"));
    setAccessibleName(QStringLiteral("待发送图片"));
    setAttribute(Qt::WA_StyledBackground);
    row_ = new QHBoxLayout(this);
    row_->setContentsMargins(chat_theme::metrics().compose.images_margins);
    row_->setSpacing(chat_theme::metrics().compose.images_spacing);
    row_->addStretch();
    hide();
}

void compose_images::set_images(QList<QImage> images)
{
    images_ = std::move(images);
    rebuild();
}

void compose_images::refresh_theme() { rebuild(); }

void compose_images::remove(int position)
{
    if (position < 0 || position >= images_.size())
    {
        return;
    }
    images_.removeAt(position);
    rebuild();
    emit changed();
}

void compose_images::rebuild()
{
    while (row_->count() > 1)
    {
        auto* item = row_->takeAt(0);
        delete item->widget();
        delete item;
    }
    for (int i = 0; i < images_.size(); ++i)
    {
        auto* preview = new QLabel(this);
        preview->setObjectName(QStringLiteral("composeImage"));
        preview->setAccessibleName(QStringLiteral("图片 %1").arg(i + 1));
        preview->setFixedSize(chat_theme::metrics().compose.thumbnail, chat_theme::metrics().compose.thumbnail);
        preview->setPixmap(thumbnail(images_[i], devicePixelRatioF()));
        auto* remove_button = new QToolButton(preview);
        remove_button->setObjectName(QStringLiteral("removeComposeImage"));
        remove_button->setAccessibleName(QStringLiteral("移除图片 %1").arg(i + 1));
        remove_button->setToolTip(remove_button->accessibleName());
        remove_button->setIcon(svg_icon(u"close", themed("text"), QSize(14, 14)));
        remove_button->setIconSize(QSize(chat_theme::metrics().compose.remove_icon, chat_theme::metrics().compose.remove_icon));
        remove_button->setFixedSize(chat_theme::metrics().compose.remove_button, chat_theme::metrics().compose.remove_button);
        remove_button->setCursor(Qt::PointingHandCursor);
        remove_button->move(chat_theme::metrics().compose.thumbnail - chat_theme::metrics().compose.remove_button - 2, 2);
        connect(remove_button, &QToolButton::clicked, this, [this, i] { remove(i); });
        row_->insertWidget(i, preview);
    }
    setVisible(!images_.isEmpty());
}
