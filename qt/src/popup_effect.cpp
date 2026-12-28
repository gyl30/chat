#include "popup_effect.hpp"

#include <QEasingCurve>
#include <QHash>
#include <QImage>
#include <QPainter>

#include <vector>

#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
constexpr int kBlurPasses = 3;
constexpr qreal kStartScale = 0.96;
constexpr qsizetype kShadowCacheLimit = 8;

void blur_line(uchar* data, int count, qsizetype step, int radius, std::vector<int>& line)
{
    line.resize(static_cast<std::size_t>(count));
    for (int i = 0; i < count; ++i)
    {
        line[static_cast<std::size_t>(i)] = data[i * step];
    }
    auto const window = 2 * radius + 1;
    int sum = 0;
    for (int i = 0; i <= radius && i < count; ++i)
    {
        sum += line[static_cast<std::size_t>(i)];
    }
    for (int i = 0; i < count; ++i)
    {
        data[i * step] = static_cast<uchar>(sum / window);
        if (auto const next = i + radius + 1; next < count)
        {
            sum += line[static_cast<std::size_t>(next)];
        }
        if (auto const last = i - radius; last >= 0)
        {
            sum -= line[static_cast<std::size_t>(last)];
        }
    }
}

void blur(QImage& image, int radius)
{
    std::vector<int> line;
    auto const stride = image.bytesPerLine();
    for (int pass = 0; pass < kBlurPasses; ++pass)
    {
        for (int y = 0; y < image.height(); ++y)
        {
            blur_line(image.scanLine(y), image.width(), 1, radius, line);
        }
        for (int x = 0; x < image.width(); ++x)
        {
            blur_line(image.bits() + x, image.height(), stride, radius, line);
        }
    }
}

int shadow_spread() { return chat_theme::metrics().popup.shadow_blur * kBlurPasses; }

QImage make_shadow(QSize size, qreal scale, QColor color)
{
    auto const spread = shadow_spread();
    QImage image((size.grownBy({spread, spread, spread, spread}).toSizeF() * scale).toSize(), QImage::Format_Alpha8);
    image.fill(0);
    {
        QPainter painter(&image);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.scale(scale, scale);
        painter.setPen(Qt::NoPen);
        painter.setBrush(color);
        painter.drawRoundedRect(
            QRectF(QPointF(spread, spread), size.toSizeF()), chat_theme::metrics().radius.dialog, chat_theme::metrics().radius.dialog);
    }
    blur(image, qRound(chat_theme::metrics().popup.shadow_blur * scale));
    image.setDevicePixelRatio(scale);
    return image;
}

QImage const& shadow_for(QSize size, qreal scale)
{
    static QHash<QString, QImage> cache;
    auto const color = themed("shadow", "popup_shadow");
    auto const key = QStringLiteral("%1x%2@%3#%4").arg(size.width()).arg(size.height()).arg(scale).arg(color.alpha());
    auto it = cache.find(key);
    if (it == cache.end())
    {
        if (cache.size() >= kShadowCacheLimit)
        {
            cache.clear();
        }
        it = cache.insert(key, make_shadow(size, scale, color));
    }
    return *it;
}
}

popup_effect::popup_effect(QObject* parent) : QGraphicsEffect(parent)
{
    animation_.setStartValue(0.0);
    animation_.setEndValue(1.0);
    animation_.setEasingCurve(QEasingCurve::OutCubic);
    connect(&animation_, &QVariantAnimation::valueChanged, this, [this](QVariant const& value) { set_progress(value.toReal()); });
}

void popup_effect::enter(int duration)
{
    animation_.stop();
    if (duration <= 0)
    {
        set_progress(1.0);
        return;
    }
    animation_.setDuration(duration);
    set_progress(0.0);
    animation_.start();
}

qreal popup_effect::progress() const { return progress_; }

QPixmap popup_effect::last_frame() const { return frame_; }

void popup_effect::set_progress(qreal progress)
{
    if (!qFuzzyCompare(progress_, progress))
    {
        progress_ = progress;
        update();
    }
}

QRectF popup_effect::boundingRectFor(QRectF const& rect) const { return rect.marginsAdded(popup_shadow_margins().toMarginsF()); }

void popup_effect::draw(QPainter* painter)
{
    QPoint offset;
    auto content = sourcePixmap(Qt::LogicalCoordinates, &offset, QGraphicsEffect::NoPad);
    if (content.isNull())
    {
        return;
    }
    frame_ = content;
    paint_popup(*painter, content, offset, progress_);
}

QMargins popup_shadow_margins()
{
    auto const spread = shadow_spread();
    return {spread, spread, spread, spread + chat_theme::metrics().popup.shadow_offset};
}

void paint_popup(QPainter& painter, QPixmap const& content, QPointF origin, qreal progress)
{
    QRectF const box(origin, content.deviceIndependentSize());
    painter.save();
    painter.setOpacity(painter.opacity() * progress);
    if (progress < 1.0)
    {
        auto const scale = kStartScale + (1.0 - kStartScale) * progress;
        auto const center = box.center();
        painter.setRenderHint(QPainter::SmoothPixmapTransform);
        painter.translate(center);
        painter.scale(scale, scale);
        painter.translate(-center);
    }
    auto const spread = shadow_spread();
    painter.drawImage(box.topLeft() + QPointF(-spread, chat_theme::metrics().popup.shadow_offset - spread),
                      shadow_for(box.size().toSize(), content.devicePixelRatio()));
    QBrush surface(content);
    surface.setTransform(QTransform::fromTranslate(box.left(), box.top()));
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(Qt::NoPen);
    painter.setBrush(surface);
    painter.drawRoundedRect(box, chat_theme::metrics().radius.dialog, chat_theme::metrics().radius.dialog);
    painter.restore();
}
