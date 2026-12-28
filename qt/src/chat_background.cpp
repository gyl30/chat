#include "chat_background.hpp"
#include "theme_manager.hpp"
#include <QLinearGradient>
#include <QPainter>
#include <QSvgRenderer>
#include <QtMath>

void paint_chat_background(QPainter& painter, const QRect& area, chat_background choice)
{
    if (choice == chat_background::kSolid)
    {
        painter.fillRect(area, themed("canvas"));
        return;
    }
    struct gradient_roles
    {
        char const* start;
        char const* end;
    };
    static constexpr gradient_roles kSchemes[]{
        {"background_jade_start", "background_jade_end"},
        {"background_sky_start", "background_sky_end"},
        {"background_sand_start", "background_sand_end"},
        {"background_night_start", "background_night_end"},
    };
    const auto& roles = kSchemes[static_cast<int>(choice) - 1];
    QLinearGradient gradient(area.topLeft(), area.bottomRight());
    gradient.setColorAt(0, themed(roles.start));
    gradient.setColorAt(1, themed(roles.end));
    painter.fillRect(area, gradient);
    static QSvgRenderer pattern(QStringLiteral(":/chat-background/linework.svg"));
    auto const tile_size = chat_theme::metrics().chat.pattern_tile;
    static QPixmap tile;
    const auto scale = painter.device()->devicePixelRatioF();
    if (tile.isNull() || tile.devicePixelRatio() != scale || tile.width() != qCeil(tile_size * scale))
    {
        tile = QPixmap(qCeil(tile_size * scale), qCeil(tile_size * scale));
        tile.setDevicePixelRatio(scale);
        tile.fill(Qt::transparent);
        QPainter texture(&tile);
        pattern.render(&texture, QRectF(0, 0, tile_size, tile_size));
    }
    painter.save();
    painter.setOpacity(themed_opacity("background_pattern"));
    painter.drawTiledPixmap(area, tile);
    painter.restore();
}
