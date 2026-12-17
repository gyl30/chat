#include "setting_row.hpp"

#include <QEvent>
#include <QHBoxLayout>
#include <QLabel>
#include <QMouseEvent>
#include <QPainter>
#include <QVBoxLayout>

#include "icons.hpp"
#include "toggle_switch.hpp"

namespace
{
constexpr int kTile = 32;
constexpr int kGlyph = 20;
}

setting_row::setting_row(QStringView icon, QColor tile, QString const& title, QString const& about, QWidget* parent)
    : QWidget(parent), icon_name_(icon.toString()), tile_(tile)
{
    setObjectName(QStringLiteral("settingRow"));
    setAttribute(Qt::WA_StyledBackground);
    setCursor(Qt::PointingHandCursor);
    auto* line = new QHBoxLayout(this);
    line->setContentsMargins(22, 11, 22, 11);
    line->setSpacing(18);
    icon_ = new QLabel(this);
    icon_->setObjectName(QStringLiteral("settingIcon"));
    icon_->setFixedSize(kTile, kTile);
    icon_->setAlignment(Qt::AlignCenter);
    line->addWidget(icon_, 0, Qt::AlignTop);
    auto* text = new QVBoxLayout;
    text->setSpacing(1);
    auto* heading = new QLabel(title, this);
    heading->setObjectName(QStringLiteral("settingTitle"));
    text->addWidget(heading);
    auto* detail = new QLabel(about, this);
    detail->setObjectName(QStringLiteral("settingAbout"));
    detail->setWordWrap(true);
    text->addWidget(detail);
    line->addLayout(text, 1);
    toggle_ = new toggle_switch(this);
    toggle_->setAccessibleName(title);
    line->addWidget(toggle_, 0, Qt::AlignVCenter);
    paint_tile();
}

void setting_row::paint_tile()
{
    QPixmap tile(QSize(kTile, kTile) * 2);
    tile.setDevicePixelRatio(2);
    tile.fill(Qt::transparent);
    QPainter painter(&tile);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    painter.setBrush(tile_);
    painter.drawRoundedRect(QRectF(0, 0, kTile, kTile), 9, 9);
    auto const glyph = (kTile - kGlyph) / 2;
    painter.drawPixmap(glyph, glyph, svg_icon(icon_name_, Qt::white, {kGlyph, kGlyph}).pixmap(kGlyph, kGlyph));
    painter.end();
    icon_->setPixmap(tile);
}

void setting_row::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton && rect().contains(event->position().toPoint()) && toggle_->isEnabled())
    {
        toggle_->click();
    }
    QWidget::mouseReleaseEvent(event);
}

void setting_row::changeEvent(QEvent* event)
{
    if (event->type() == QEvent::EnabledChange)
    {
        setCursor(isEnabled() ? Qt::PointingHandCursor : Qt::ArrowCursor);
    }
    QWidget::changeEvent(event);
}
