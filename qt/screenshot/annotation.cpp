#include "annotation.hpp"

#include <algorithm>
#include <cmath>
#include <numbers>
#include <QFontMetricsF>
#include <QPainter>
#include <QPainterPath>
#include <QPainterPathStroker>
#include <QPolygonF>

namespace
{

constexpr qreal kArrowAngle = std::numbers::pi / 7;
constexpr qreal kHitSlop = 4;
constexpr int kMinimumTextPixels = 8;
constexpr int kMaximumTextPixels = 200;

bool near(QPainterPath const& path, QPointF point, qreal width)
{
    QPainterPathStroker stroker;
    stroker.setWidth(width + kHitSlop * 2);
    stroker.setCapStyle(Qt::RoundCap);
    stroker.setJoinStyle(Qt::RoundJoin);
    return stroker.createStroke(path).contains(point);
}

class two_point_annotation : public annotation
{
   public:
    two_point_annotation(annotation_style const& style, QPointF start) : annotation(style), start_(start), end_(start) {}

    void drag_to(QPointF point) override { end_ = point; }

    bool empty() const override
    {
        auto const area = rect();
        return area.width() < 2 || area.height() < 2;
    }

    QRectF bounds() const override { return rect(); }

    void move_by(QPointF delta) override
    {
        start_ += delta;
        end_ += delta;
    }

    std::vector<QPointF> handles() const override
    {
        auto const middle = (start_ + end_) / 2;
        return {start_,
                {middle.x(), start_.y()},
                {end_.x(), start_.y()},
                {end_.x(), middle.y()},
                end_,
                {middle.x(), end_.y()},
                {start_.x(), end_.y()},
                {start_.x(), middle.y()}};
    }

    void drag_handle(std::size_t index, QPointF point) override
    {
        if (index == 0 || index == 6 || index == 7)
        {
            start_.setX(point.x());
        }
        if (index == 2 || index == 3 || index == 4)
        {
            end_.setX(point.x());
        }
        if (index == 0 || index == 1 || index == 2)
        {
            start_.setY(point.y());
        }
        if (index == 4 || index == 5 || index == 6)
        {
            end_.setY(point.y());
        }
    }

   protected:
    two_point_annotation(two_point_annotation const&) = default;

    QRectF rect() const { return QRectF(start_, end_).normalized(); }

    QPen pen() const
    {
        QPen pen(style_.color, stroke_width(style_.size));
        pen.setJoinStyle(Qt::MiterJoin);
        return pen;
    }

    QPointF start_;
    QPointF end_;
};

class rectangle_annotation final : public two_point_annotation
{
   public:
    using two_point_annotation::two_point_annotation;

    std::unique_ptr<annotation> clone() const override { return std::make_unique<rectangle_annotation>(*this); }

    bool contains(QPointF point) const override
    {
        QPainterPath path;
        path.addRect(rect());
        return near(path, point, stroke_width(style_.size));
    }

    void paint(QPainter& painter, QImage const&) const override
    {
        painter.setPen(pen());
        painter.setBrush(Qt::NoBrush);
        painter.drawRect(rect());
    }
};

class ellipse_annotation final : public two_point_annotation
{
   public:
    using two_point_annotation::two_point_annotation;

    std::unique_ptr<annotation> clone() const override { return std::make_unique<ellipse_annotation>(*this); }

    bool contains(QPointF point) const override
    {
        QPainterPath path;
        path.addEllipse(rect());
        return near(path, point, stroke_width(style_.size));
    }

    void paint(QPainter& painter, QImage const&) const override
    {
        painter.setPen(pen());
        painter.setBrush(Qt::NoBrush);
        painter.drawEllipse(rect());
    }
};

class arrow_annotation final : public two_point_annotation
{
   public:
    using two_point_annotation::two_point_annotation;

    std::unique_ptr<annotation> clone() const override { return std::make_unique<arrow_annotation>(*this); }

    bool empty() const override { return QLineF(start_, end_).length() < 4; }

    bool contains(QPointF point) const override
    {
        QPainterPath path(start_);
        path.lineTo(end_);
        return near(path, point, stroke_width(style_.size) * 2);
    }

    std::vector<QPointF> handles() const override { return {start_, end_}; }

    void drag_handle(std::size_t index, QPointF point) override { (index == 0 ? start_ : end_) = point; }

    void paint(QPainter& painter, QImage const&) const override
    {
        QLineF const line(start_, end_);
        auto const width = stroke_width(style_.size);
        auto const head = std::min(10 + width * 3, line.length() * 0.6);
        auto const angle = std::atan2(-line.dy(), -line.dx());
        QPolygonF tip{end_,
                      end_ + QPointF(std::cos(angle + kArrowAngle), std::sin(angle + kArrowAngle)) * head,
                      end_ + QPointF(std::cos(angle - kArrowAngle), std::sin(angle - kArrowAngle)) * head};
        auto shaft = line;
        shaft.setLength(std::max(0.0, line.length() - head * std::cos(kArrowAngle) * 0.8));
        QPen stroke(style_.color, width, Qt::SolidLine, Qt::RoundCap);
        painter.setPen(stroke);
        painter.drawLine(shaft);
        painter.setPen(Qt::NoPen);
        painter.setBrush(style_.color);
        painter.drawPolygon(tip);
    }
};

class mosaic_annotation final : public two_point_annotation
{
   public:
    using two_point_annotation::two_point_annotation;

    std::unique_ptr<annotation> clone() const override { return std::make_unique<mosaic_annotation>(*this); }

    bool contains(QPointF point) const override { return rect().contains(point); }

    void paint(QPainter& painter, QImage const& source) const override
    {
        auto const ratio = source.devicePixelRatio();
        auto const area = rect().toAlignedRect() & QRect(QPoint{}, (QSizeF(source.size()) / ratio).toSize());
        auto const physical = QRectF(area.x() * ratio, area.y() * ratio, area.width() * ratio, area.height() * ratio).toAlignedRect() & source.rect();
        if (physical.isEmpty())
        {
            return;
        }
        auto const block = std::max(1, static_cast<int>((6 + style_.size * 4) * ratio));
        auto const cells = QSize(std::max(1, physical.width() / block), std::max(1, physical.height() / block));
        auto const small = source.copy(physical).scaled(cells, Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
        painter.save();
        painter.setRenderHint(QPainter::SmoothPixmapTransform, false);
        painter.drawImage(QRectF(area), small);
        painter.restore();
    }
};

class pen_annotation final : public annotation
{
   public:
    pen_annotation(annotation_style const& style, QPointF start) : annotation(style) { path_.moveTo(start); }

    std::unique_ptr<annotation> clone() const override { return std::make_unique<pen_annotation>(*this); }

    void drag_to(QPointF point) override { path_.lineTo(point); }

    bool empty() const override { return path_.elementCount() < 2; }

    bool contains(QPointF point) const override { return near(path_, point, stroke_width(style_.size)); }

    QRectF bounds() const override { return path_.boundingRect(); }

    void move_by(QPointF delta) override { path_.translate(delta); }

    void paint(QPainter& painter, QImage const&) const override
    {
        painter.setPen(QPen(style_.color, stroke_width(style_.size), Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        painter.setBrush(Qt::NoBrush);
        painter.drawPath(path_);
    }

   private:
    QPainterPath path_;
};

}

text_annotation::text_annotation(QString text, QFont const& font, annotation_style const& style, QPointF baseline)
    : annotation(style), text_(std::move(text)), font_(font), baseline_(baseline)
{
    if (font_.pixelSize() <= 0)
    {
        font_.setPixelSize(text_pixel_size(style.size));
    }
}

std::unique_ptr<annotation> text_annotation::clone() const { return std::make_unique<text_annotation>(*this); }

bool text_annotation::empty() const { return text_.trimmed().isEmpty(); }

bool text_annotation::contains(QPointF point) const { return bounds().adjusted(-kHitSlop, -kHitSlop, kHitSlop, kHitSlop).contains(point); }

QRectF text_annotation::bounds() const
{
    QFontMetricsF const metrics(font_);
    return {baseline_.x(), baseline_.y() - metrics.ascent(), metrics.horizontalAdvance(text_), metrics.height()};
}

std::vector<QPointF> text_annotation::handles() const
{
    auto const area = bounds();
    return {area.topLeft(), area.topRight(), area.bottomRight(), area.bottomLeft()};
}

void text_annotation::drag_handle(std::size_t index, QPointF point)
{
    auto const area = bounds();
    auto const anchor = handles()[(index + 2) % 4];
    auto const scale =
        std::max(std::abs(point.x() - anchor.x()) / std::max(1.0, area.width()), std::abs(point.y() - anchor.y()) / std::max(1.0, area.height()));
    font_.setPixelSize(std::clamp(static_cast<int>(std::lround(font_.pixelSize() * scale)), kMinimumTextPixels, kMaximumTextPixels));
    auto const size = bounds().size();
    auto const left = index == 1 || index == 2 ? anchor.x() : anchor.x() - size.width();
    auto const top = index == 2 || index == 3 ? anchor.y() : anchor.y() - size.height();
    baseline_ = {left, top + QFontMetricsF(font_).ascent()};
}

void text_annotation::set_style(annotation_style const& style)
{
    if (style.size != style_.size)
    {
        font_.setPixelSize(text_pixel_size(style.size));
    }
    style_ = style;
}

void text_annotation::paint(QPainter& painter, QImage const&) const
{
    painter.setFont(font_);
    painter.setPen(style_.color);
    painter.drawText(baseline_, text_);
}

qreal stroke_width(int size) { return 2 + std::clamp(size, 0, 2) * 2; }

int text_pixel_size(int size) { return 16 + std::clamp(size, 0, 2) * 6; }

std::unique_ptr<annotation> make_annotation(capture_tool tool, annotation_style const& style, QPointF start)
{
    switch (tool)
    {
        case capture_tool::kRectangle:
            return std::make_unique<rectangle_annotation>(style, start);
        case capture_tool::kEllipse:
            return std::make_unique<ellipse_annotation>(style, start);
        case capture_tool::kArrow:
            return std::make_unique<arrow_annotation>(style, start);
        case capture_tool::kPen:
            return std::make_unique<pen_annotation>(style, start);
        case capture_tool::kMosaic:
            return std::make_unique<mosaic_annotation>(style, start);
        case capture_tool::kSelect:
        case capture_tool::kText:
            break;
    }
    return {};
}
