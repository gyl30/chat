#ifndef CHAT_QT_SCREENSHOT_ANNOTATION_HPP
#define CHAT_QT_SCREENSHOT_ANNOTATION_HPP

#include <cstddef>
#include <memory>
#include <vector>
#include <QColor>
#include <QFont>
#include <QImage>
#include <QPointF>
#include <QRectF>
#include <QString>

class QPainter;

enum class capture_tool
{
    kSelect,
    kRectangle,
    kEllipse,
    kArrow,
    kPen,
    kMosaic,
    kText,
};

struct annotation_style
{
    QColor color;
    int size = 1;
};

class annotation
{
   public:
    virtual ~annotation() = default;
    virtual std::unique_ptr<annotation> clone() const = 0;
    virtual void drag_to(QPointF point) = 0;
    virtual void paint(QPainter& painter, QImage const& source) const = 0;
    virtual bool empty() const = 0;
    virtual bool contains(QPointF point) const = 0;
    virtual QRectF bounds() const = 0;
    virtual void move_by(QPointF delta) = 0;
    virtual std::vector<QPointF> handles() const { return {}; }
    virtual void drag_handle(std::size_t, QPointF) {}
    virtual void set_style(annotation_style const& style) { style_ = style; }
    annotation_style const& style() const { return style_; }

   protected:
    explicit annotation(annotation_style const& style) : style_(style) {}
    annotation(annotation const&) = default;

    annotation_style style_;
};

class text_annotation final : public annotation
{
   public:
    text_annotation(QString text, QFont const& font, annotation_style const& style, QPointF baseline);
    std::unique_ptr<annotation> clone() const override;
    void drag_to(QPointF) override {}
    void paint(QPainter& painter, QImage const& source) const override;
    bool empty() const override;
    bool contains(QPointF point) const override;
    QRectF bounds() const override;
    void move_by(QPointF delta) override { baseline_ += delta; }
    std::vector<QPointF> handles() const override;
    void drag_handle(std::size_t index, QPointF point) override;
    void set_style(annotation_style const& style) override;
    QString const& text() const { return text_; }
    QFont const& font() const { return font_; }
    QPointF baseline() const { return baseline_; }

   private:
    QString text_;
    QFont font_;
    QPointF baseline_;
};

qreal stroke_width(int size);
int text_pixel_size(int size);
std::unique_ptr<annotation> make_annotation(capture_tool tool, annotation_style const& style, QPointF start);

#endif
