#ifndef CHAT_QT_SCREENSHOT_CAPTURE_OVERLAY_HPP
#define CHAT_QT_SCREENSHOT_CAPTURE_OVERLAY_HPP

#include "annotation.hpp"
#include "screen_grabber.hpp"

#include <cstddef>
#include <memory>
#include <optional>
#include <vector>
#include <QWidget>

class QLineEdit;
class capture_toolbar;

class capture_overlay final : public QWidget
{
    Q_OBJECT

   public:
    explicit capture_overlay(screen_shot shot);
    ~capture_overlay() override;
    bool has_selection() const { return !selection_.isEmpty(); }
    QRect selection() const { return selection_; }
    void set_locked(bool locked);
    void clear();
    QImage rendered();

   signals:
    void selection_changed(bool selected);
    void finish_requested();
    void copy_requested();
    void save_requested();
    void cancel_requested();

   protected:
    bool eventFilter(QObject* object, QEvent* event) override;
    void paintEvent(QPaintEvent* event) override;
    void showEvent(QShowEvent* event) override;
    void leaveEvent(QEvent* event) override;
    void mousePressEvent(QMouseEvent* event) override;
    void mouseMoveEvent(QMouseEvent* event) override;
    void mouseReleaseEvent(QMouseEvent* event) override;
    void mouseDoubleClickEvent(QMouseEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;

   private:
    enum class drag_mode
    {
        kNone,
        kCreate,
        kMove,
        kResize,
        kDraw,
        kShift,
        kHandle,
    };

    using annotation_list = std::vector<std::unique_ptr<annotation>>;

    qreal ratio() const { return image_.devicePixelRatio(); }
    QRect physical(QRect area) const;
    Qt::Edges edges_at(QPoint point) const;
    bool magnifier_visible() const;
    void update_cursor(QPoint point);
    void place_toolbar();
    annotation_list snapshot() const;
    void remember();
    void begin_change(drag_mode mode);
    void select(int index);
    int annotation_at(QPoint point) const;
    std::optional<std::size_t> handle_at(QPoint point) const;
    void apply_style(annotation_style const& style);
    void remove_selected();
    void begin_text(QPoint point);
    void edit_text(int index);
    void open_editor(QPointF baseline, QString const& text, annotation_style const& style, int pixels);
    void style_editor(QPointF baseline);
    void fit_editor();
    void commit_text();
    void cancel_text();
    void close_editor();
    void undo();
    void request(void (capture_overlay::*signal)());
    void paint_size(QPainter& painter) const;
    void paint_selected(QPainter& painter) const;
    void paint_magnifier(QPainter& painter) const;

    QImage image_;
    QRect selection_;
    QRect origin_;
    QPoint press_;
    QPoint cursor_;
    QPoint last_;
    bool hovering_ = false;
    bool locked_ = false;
    drag_mode mode_ = drag_mode::kNone;
    Qt::Edges edges_;
    annotation_list annotations_;
    annotation_list pending_;
    std::vector<annotation_list> history_;
    std::unique_ptr<annotation> current_;
    int selected_ = -1;
    int editing_ = -1;
    std::size_t handle_ = 0;
    bool modified_ = false;
    annotation_style editor_style_;
    int editor_pixels_ = 0;
    int editor_baseline_ = 0;
    capture_toolbar* toolbar_ = nullptr;
    QLineEdit* editor_ = nullptr;
};

#endif
