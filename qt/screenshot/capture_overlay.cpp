#include "capture_overlay.hpp"
#include "capture_toolbar.hpp"

#include <algorithm>
#include <cmath>
#include <utility>
#include <QCursor>
#include <QKeyEvent>
#include <QLineEdit>
#include <QMouseEvent>
#include <QPainter>
#include <QScreen>
#include <QTextLayout>

namespace
{

constexpr int kGrip = 5;
constexpr int kGap = 6;
constexpr int kMinimumDrag = 3;
constexpr int kLensCells = 25;
constexpr int kLensZoom = 5;
constexpr int kLensInfo = 38;
constexpr int kEditorMargin = 2;
QColor const kAccent(0x2362C8);
QColor const kShade(0, 0, 0, 110);

struct line_metrics
{
    qreal ascent = 0;
    qreal height = 0;
    qreal width = 0;
};

line_metrics measure(QString const& text, QFont const& font)
{
    QTextLayout layout(text, font);
    layout.beginLayout();
    auto line = layout.createLine();
    layout.endLayout();
    return {line.ascent(), line.height(), line.naturalTextWidth()};
}

bool same_style(annotation_style const& left, annotation_style const& right) { return left.color == right.color && left.size == right.size; }

Qt::CursorShape handle_cursor(std::size_t index, std::size_t count)
{
    if (count == 4)
    {
        return index % 2 == 0 ? Qt::SizeFDiagCursor : Qt::SizeBDiagCursor;
    }
    if (count != 8)
    {
        return Qt::SizeAllCursor;
    }
    constexpr Qt::CursorShape kShapes[] = {Qt::SizeFDiagCursor,
                                           Qt::SizeVerCursor,
                                           Qt::SizeBDiagCursor,
                                           Qt::SizeHorCursor,
                                           Qt::SizeFDiagCursor,
                                           Qt::SizeVerCursor,
                                           Qt::SizeBDiagCursor,
                                           Qt::SizeHorCursor};
    return kShapes[index];
}

QString size_text(QRect area) { return QStringLiteral("%1 × %2").arg(area.width()).arg(area.height()); }

}

capture_overlay::capture_overlay(screen_shot shot)
    : QWidget(nullptr, Qt::FramelessWindowHint | Qt::WindowStaysOnTopHint), image_(std::move(shot.image))
{
    setObjectName(QStringLiteral("screenCaptureOverlay"));
    setMouseTracking(true);
    setFocusPolicy(Qt::StrongFocus);
    setCursor(Qt::CrossCursor);
    if (shot.screen)
    {
        setScreen(shot.screen);
        setGeometry(shot.screen->geometry());
    }
    else
    {
        resize((QSizeF(image_.size()) / ratio()).toSize());
    }
    toolbar_ = new capture_toolbar(this);
    toolbar_->hide();
    connect(toolbar_,
            &capture_toolbar::tool_changed,
            this,
            [this]
            {
                commit_text();
                select(-1);
                place_toolbar();
                update_cursor(mapFromGlobal(QCursor::pos()));
                update();
            });
    connect(toolbar_, &capture_toolbar::style_changed, this, &capture_overlay::apply_style);
    connect(toolbar_, &capture_toolbar::undo_requested, this, &capture_overlay::undo);
    connect(toolbar_, &capture_toolbar::save_requested, this, [this] { request(&capture_overlay::save_requested); });
    connect(toolbar_, &capture_toolbar::copy_requested, this, [this] { request(&capture_overlay::copy_requested); });
    connect(toolbar_, &capture_toolbar::finish_requested, this, [this] { request(&capture_overlay::finish_requested); });
    connect(toolbar_, &capture_toolbar::cancel_requested, this, &capture_overlay::cancel_requested);
}

capture_overlay::~capture_overlay() = default;

void capture_overlay::set_locked(bool locked)
{
    locked_ = locked;
    update_cursor(mapFromGlobal(QCursor::pos()));
    update();
}

void capture_overlay::clear()
{
    auto const had = has_selection();
    cancel_text();
    selection_ = {};
    annotations_.clear();
    history_.clear();
    pending_.clear();
    current_.reset();
    selected_ = -1;
    mode_ = drag_mode::kNone;
    toolbar_->reset();
    toolbar_->set_undo_enabled(false);
    toolbar_->hide();
    update_cursor(mapFromGlobal(QCursor::pos()));
    update();
    if (had)
    {
        emit selection_changed(false);
    }
}

QImage capture_overlay::rendered()
{
    commit_text();
    auto const source = physical(selection_);
    auto result = image_.copy(source);
    result.setDevicePixelRatio(ratio());
    {
        QPainter painter(&result);
        painter.setRenderHint(QPainter::Antialiasing);
        painter.translate(-QPointF(source.topLeft()) / ratio());
        for (auto const& item : annotations_)
        {
            item->paint(painter, image_);
        }
    }
    result.setDevicePixelRatio(1);
    return result;
}

QRect capture_overlay::physical(QRect area) const
{
    auto const scale = ratio();
    return QRectF(area.x() * scale, area.y() * scale, area.width() * scale, area.height() * scale).toAlignedRect() & image_.rect();
}

Qt::Edges capture_overlay::edges_at(QPoint point) const
{
    if (!has_selection() || !selection_.adjusted(-kGrip, -kGrip, kGrip, kGrip).contains(point))
    {
        return {};
    }
    Qt::Edges edges;
    if (std::abs(point.x() - selection_.left()) <= kGrip)
    {
        edges |= Qt::LeftEdge;
    }
    else if (std::abs(point.x() - selection_.right()) <= kGrip)
    {
        edges |= Qt::RightEdge;
    }
    if (std::abs(point.y() - selection_.top()) <= kGrip)
    {
        edges |= Qt::TopEdge;
    }
    else if (std::abs(point.y() - selection_.bottom()) <= kGrip)
    {
        edges |= Qt::BottomEdge;
    }
    return edges;
}

bool capture_overlay::magnifier_visible() const
{
    return !locked_ && hovering_ && (mode_ == drag_mode::kCreate || mode_ == drag_mode::kResize || (!has_selection() && mode_ == drag_mode::kNone));
}

void capture_overlay::update_cursor(QPoint point)
{
    if (locked_)
    {
        setCursor(Qt::ArrowCursor);
        return;
    }
    if (!has_selection())
    {
        setCursor(Qt::CrossCursor);
        return;
    }
    if (auto const handle = handle_at(point))
    {
        setCursor(handle_cursor(*handle, annotations_[selected_]->handles().size()));
        return;
    }
    if (annotation_at(point) >= 0)
    {
        setCursor(Qt::SizeAllCursor);
        return;
    }
    auto const tool = toolbar_->tool();
    if (tool != capture_tool::kSelect)
    {
        setCursor(!selection_.contains(point) ? Qt::ArrowCursor : tool == capture_tool::kText ? Qt::IBeamCursor : Qt::CrossCursor);
        return;
    }
    auto const edges = edges_at(point);
    auto const diagonal = edges == (Qt::LeftEdge | Qt::TopEdge) || edges == (Qt::RightEdge | Qt::BottomEdge);
    auto const anti = edges == (Qt::RightEdge | Qt::TopEdge) || edges == (Qt::LeftEdge | Qt::BottomEdge);
    if (diagonal)
    {
        setCursor(Qt::SizeFDiagCursor);
    }
    else if (anti)
    {
        setCursor(Qt::SizeBDiagCursor);
    }
    else if (edges & (Qt::LeftEdge | Qt::RightEdge))
    {
        setCursor(Qt::SizeHorCursor);
    }
    else if (edges)
    {
        setCursor(Qt::SizeVerCursor);
    }
    else
    {
        setCursor(selection_.contains(point) ? Qt::SizeAllCursor : Qt::ArrowCursor);
    }
}

void capture_overlay::place_toolbar()
{
    if (!has_selection() || mode_ != drag_mode::kNone)
    {
        toolbar_->hide();
        return;
    }
    toolbar_->adjustSize();
    auto const size = toolbar_->size();
    auto x = selection_.right() + 1 - size.width();
    auto y = selection_.bottom() + 1 + kGap;
    if (y + size.height() > height())
    {
        y = selection_.top() - kGap - size.height();
    }
    if (y < 0)
    {
        y = selection_.bottom() + 1 - kGap - size.height();
    }
    x = std::clamp(x, 0, std::max(0, width() - size.width()));
    y = std::clamp(y, 0, std::max(0, height() - size.height()));
    toolbar_->move(x, y);
    toolbar_->show();
    toolbar_->raise();
}

capture_overlay::annotation_list capture_overlay::snapshot() const
{
    annotation_list copy;
    copy.reserve(annotations_.size());
    for (auto const& item : annotations_)
    {
        copy.push_back(item->clone());
    }
    return copy;
}

void capture_overlay::remember()
{
    history_.push_back(snapshot());
    toolbar_->set_undo_enabled(true);
}

void capture_overlay::begin_change(drag_mode mode)
{
    pending_ = snapshot();
    modified_ = false;
    mode_ = mode;
}

void capture_overlay::select(int index)
{
    selected_ = index;
    toolbar_->show_style(index >= 0 ? std::optional(annotations_[index]->style()) : std::nullopt);
    place_toolbar();
    update();
}

int capture_overlay::annotation_at(QPoint point) const
{
    if (!selection_.contains(point))
    {
        return -1;
    }
    for (auto index = static_cast<int>(annotations_.size()) - 1; index >= 0; --index)
    {
        if (index != editing_ && annotations_[index]->contains(point))
        {
            return index;
        }
    }
    return -1;
}

std::optional<std::size_t> capture_overlay::handle_at(QPoint point) const
{
    if (selected_ < 0)
    {
        return std::nullopt;
    }
    auto const handles = annotations_[selected_]->handles();
    for (std::size_t index = 0; index < handles.size(); ++index)
    {
        if ((handles[index] - QPointF(point)).manhattanLength() <= kGrip + 1)
        {
            return index;
        }
    }
    return std::nullopt;
}

void capture_overlay::apply_style(annotation_style const& style)
{
    if (editor_)
    {
        if (style.size != editor_style_.size)
        {
            editor_pixels_ = text_pixel_size(style.size);
        }
        editor_style_ = style;
        style_editor(editor_->pos() + QPointF(kEditorMargin, editor_baseline_));
        return;
    }
    if (selected_ < 0 || same_style(annotations_[selected_]->style(), style))
    {
        return;
    }
    remember();
    annotations_[selected_]->set_style(style);
    update();
}

void capture_overlay::remove_selected()
{
    if (selected_ < 0)
    {
        return;
    }
    remember();
    annotations_.erase(annotations_.begin() + selected_);
    select(-1);
}

void capture_overlay::begin_text(QPoint point)
{
    auto const& style = toolbar_->style();
    auto font = this->font();
    font.setPixelSize(text_pixel_size(style.size));
    open_editor(QPointF(point.x(), point.y() + QFontMetrics(font).ascent() / 2.0), {}, style, font.pixelSize());
}

void capture_overlay::edit_text(int index)
{
    auto const* item = dynamic_cast<text_annotation const*>(annotations_[index].get());
    if (!item)
    {
        return;
    }
    select(-1);
    editing_ = index;
    toolbar_->show_style(item->style());
    open_editor(item->baseline(), item->text(), item->style(), item->font().pixelSize());
    place_toolbar();
}

void capture_overlay::open_editor(QPointF baseline, QString const& text, annotation_style const& style, int pixels)
{
    editor_ = new QLineEdit(this);
    editor_->setObjectName(QStringLiteral("captureTextEditor"));
    editor_->setFrame(false);
    editor_->setContentsMargins(0, 0, 0, 0);
    editor_->setAlignment(Qt::AlignLeft | Qt::AlignTop);
    editor_->setText(text);
    editor_style_ = style;
    editor_pixels_ = pixels;
    connect(editor_, &QLineEdit::textChanged, this, &capture_overlay::fit_editor);
    style_editor(baseline);
    editor_->installEventFilter(this);
    editor_->show();
    editor_->setFocus();
    update();
}

void capture_overlay::style_editor(QPointF baseline)
{
    auto font = this->font();
    font.setPixelSize(editor_pixels_);
    editor_->setFont(font);
    auto palette = editor_->palette();
    palette.setColor(QPalette::Text, editor_style_.color);
    palette.setColor(QPalette::Base, Qt::transparent);
    editor_->setPalette(palette);
    QFontMetrics const metrics(font);
    auto const line = measure(QStringLiteral("中Ag"), font);
    auto const pad = static_cast<int>(std::ceil(std::max(0.0, line.ascent - metrics.ascent()))) + 1;
    editor_->setTextMargins(0, pad, 0, 0);
    editor_baseline_ = pad + 1 + metrics.ascent();
    editor_->setFixedHeight(editor_baseline_ + static_cast<int>(std::ceil(line.height - line.ascent)) + kEditorMargin);
    editor_->move(qRound(baseline.x()) - kEditorMargin, qRound(baseline.y()) - editor_baseline_);
    fit_editor();
}

void capture_overlay::fit_editor()
{
    auto const step = QFontMetrics(editor_->font()).averageCharWidth();
    auto const wanted = static_cast<int>(std::ceil(measure(editor_->text(), editor_->font()).width)) + kEditorMargin * 2 + step;
    editor_->setFixedWidth(std::clamp(wanted, step * 2, std::max(1, width() - editor_->x())));
    update();
}

void capture_overlay::commit_text()
{
    if (!editor_)
    {
        return;
    }
    auto item =
        std::make_unique<text_annotation>(editor_->text(), editor_->font(), editor_style_, editor_->pos() + QPointF(kEditorMargin, editor_baseline_));
    auto const index = std::exchange(editing_, -1);
    if (index >= 0)
    {
        auto const& old = static_cast<text_annotation const&>(*annotations_[index]);
        if (old.text() != item->text() || !same_style(old.style(), item->style()) || old.baseline() != item->baseline() ||
            old.font().pixelSize() != item->font().pixelSize())
        {
            remember();
            if (item->empty())
            {
                annotations_.erase(annotations_.begin() + index);
            }
            else
            {
                annotations_[index] = std::move(item);
            }
        }
    }
    else if (!item->empty())
    {
        remember();
        annotations_.push_back(std::move(item));
    }
    close_editor();
}

void capture_overlay::cancel_text()
{
    if (editor_)
    {
        editing_ = -1;
        close_editor();
    }
}

void capture_overlay::close_editor()
{
    auto* editor = std::exchange(editor_, nullptr);
    editor->removeEventFilter(this);
    editor->hide();
    editor->deleteLater();
    toolbar_->show_style(std::nullopt);
    place_toolbar();
    setFocus();
    update();
}

void capture_overlay::undo()
{
    if (editor_)
    {
        cancel_text();
        return;
    }
    if (history_.empty())
    {
        return;
    }
    annotations_ = std::move(history_.back());
    history_.pop_back();
    toolbar_->set_undo_enabled(!history_.empty());
    select(-1);
}

void capture_overlay::request(void (capture_overlay::*signal)())
{
    commit_text();
    if (has_selection())
    {
        emit(this->*signal)();
    }
}

bool capture_overlay::eventFilter(QObject* object, QEvent* event)
{
    if (object == editor_ && event->type() == QEvent::KeyPress)
    {
        auto const key = static_cast<QKeyEvent*>(event)->key();
        if (key == Qt::Key_Return || key == Qt::Key_Enter)
        {
            commit_text();
            return true;
        }
        if (key == Qt::Key_Escape)
        {
            cancel_text();
            return true;
        }
    }
    return QWidget::eventFilter(object, event);
}

void capture_overlay::showEvent(QShowEvent* event)
{
    QWidget::showEvent(event);
    cursor_ = mapFromGlobal(QCursor::pos());
    hovering_ = rect().contains(cursor_);
}

void capture_overlay::leaveEvent(QEvent* event)
{
    hovering_ = false;
    update();
    QWidget::leaveEvent(event);
}

void capture_overlay::mousePressEvent(QMouseEvent* event)
{
    auto const point = event->position().toPoint();
    cursor_ = point;
    if (event->button() == Qt::RightButton)
    {
        if (editor_)
        {
            cancel_text();
        }
        else if (has_selection())
        {
            clear();
        }
        else if (!locked_)
        {
            emit cancel_requested();
        }
        return;
    }
    if (event->button() != Qt::LeftButton || locked_)
    {
        return;
    }
    commit_text();
    press_ = point;
    last_ = point;
    if (!has_selection())
    {
        mode_ = drag_mode::kCreate;
        update();
        return;
    }
    if (auto const handle = handle_at(point))
    {
        handle_ = *handle;
        begin_change(drag_mode::kHandle);
        return;
    }
    if (auto const hit = annotation_at(point); hit >= 0)
    {
        select(hit);
        begin_change(drag_mode::kShift);
        return;
    }
    if (selected_ >= 0)
    {
        select(-1);
    }
    auto const tool = toolbar_->tool();
    if (tool == capture_tool::kSelect)
    {
        edges_ = edges_at(point);
        if (!edges_ && !selection_.contains(point))
        {
            return;
        }
        mode_ = edges_ ? drag_mode::kResize : drag_mode::kMove;
        origin_ = selection_;
        toolbar_->hide();
        return;
    }
    if (!selection_.contains(point))
    {
        return;
    }
    if (tool == capture_tool::kText)
    {
        begin_text(point);
        return;
    }
    current_ = make_annotation(tool, toolbar_->style(), point);
    mode_ = drag_mode::kDraw;
}

void capture_overlay::mouseMoveEvent(QMouseEvent* event)
{
    auto const point = event->position().toPoint();
    cursor_ = point;
    hovering_ = true;
    auto const delta = point - press_;
    switch (mode_)
    {
        case drag_mode::kCreate:
            if (delta.manhattanLength() >= kMinimumDrag)
            {
                selection_ = QRect(press_, point).normalized() & rect();
            }
            break;
        case drag_mode::kMove:
        {
            auto moved = origin_.translated(delta);
            moved.moveLeft(std::clamp(moved.left(), 0, std::max(0, width() - moved.width())));
            moved.moveTop(std::clamp(moved.top(), 0, std::max(0, height() - moved.height())));
            selection_ = moved;
            break;
        }
        case drag_mode::kResize:
        {
            auto area = origin_;
            if (edges_ & Qt::LeftEdge)
            {
                area.setLeft(origin_.left() + delta.x());
            }
            if (edges_ & Qt::RightEdge)
            {
                area.setRight(origin_.right() + delta.x());
            }
            if (edges_ & Qt::TopEdge)
            {
                area.setTop(origin_.top() + delta.y());
            }
            if (edges_ & Qt::BottomEdge)
            {
                area.setBottom(origin_.bottom() + delta.y());
            }
            area = area.normalized() & rect();
            if (!area.isEmpty())
            {
                selection_ = area;
            }
            break;
        }
        case drag_mode::kDraw:
            current_->drag_to(point);
            break;
        case drag_mode::kShift:
            annotations_[selected_]->move_by(point - last_);
            last_ = point;
            modified_ = true;
            break;
        case drag_mode::kHandle:
            annotations_[selected_]->drag_handle(handle_, point);
            modified_ = true;
            break;
        case drag_mode::kNone:
            update_cursor(point);
            break;
    }
    update();
}

void capture_overlay::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton || mode_ == drag_mode::kNone)
    {
        return;
    }
    if (mode_ == drag_mode::kCreate)
    {
        if (selection_.width() < kMinimumDrag || selection_.height() < kMinimumDrag)
        {
            selection_ = rect();
        }
        emit selection_changed(true);
    }
    auto const finished = std::exchange(mode_, drag_mode::kNone);
    if ((finished == drag_mode::kShift || finished == drag_mode::kHandle) && modified_)
    {
        history_.push_back(std::move(pending_));
        toolbar_->set_undo_enabled(true);
    }
    pending_.clear();
    if (finished == drag_mode::kDraw && current_ && !current_->empty())
    {
        remember();
        annotations_.push_back(std::move(current_));
        select(static_cast<int>(annotations_.size()) - 1);
    }
    current_.reset();
    place_toolbar();
    update_cursor(event->position().toPoint());
    update();
}

void capture_overlay::mouseDoubleClickEvent(QMouseEvent* event)
{
    auto const point = event->position().toPoint();
    if (auto const hit = event->button() == Qt::LeftButton && !locked_ ? annotation_at(point) : -1;
        hit >= 0 && dynamic_cast<text_annotation const*>(annotations_[hit].get()))
    {
        commit_text();
        edit_text(hit);
        return;
    }
    if (event->button() == Qt::LeftButton && !locked_ && selection_.contains(event->position().toPoint()) && toolbar_->tool() != capture_tool::kText)
    {
        request(&capture_overlay::finish_requested);
        return;
    }
    mousePressEvent(event);
}

void capture_overlay::keyPressEvent(QKeyEvent* event)
{
    if (event->key() == Qt::Key_Escape)
    {
        emit cancel_requested();
    }
    else if (event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter)
    {
        request(&capture_overlay::finish_requested);
    }
    else if ((event->key() == Qt::Key_Delete || event->key() == Qt::Key_Backspace) && selected_ >= 0)
    {
        remove_selected();
    }
    else if (event->matches(QKeySequence::Undo))
    {
        undo();
    }
    else if (event->matches(QKeySequence::Copy))
    {
        request(&capture_overlay::copy_requested);
    }
    else if (event->matches(QKeySequence::Save))
    {
        request(&capture_overlay::save_requested);
    }
    else
    {
        QWidget::keyPressEvent(event);
    }
}

void capture_overlay::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    painter.drawImage(QRectF(rect()), image_);
    if (has_selection())
    {
        painter.save();
        painter.setClipRect(selection_);
        painter.setRenderHint(QPainter::Antialiasing);
        for (std::size_t index = 0; index < annotations_.size(); ++index)
        {
            if (static_cast<int>(index) != editing_)
            {
                annotations_[index]->paint(painter, image_);
            }
        }
        if (current_)
        {
            current_->paint(painter, image_);
        }
        painter.restore();
    }
    painter.save();
    painter.setClipRegion(QRegion(rect()).subtracted(QRegion(selection_)));
    painter.fillRect(rect(), kShade);
    painter.restore();
    if (has_selection())
    {
        painter.setPen(QPen(kAccent, 1));
        painter.setBrush(Qt::NoBrush);
        painter.drawRect(selection_.adjusted(0, 0, -1, -1));
        if (toolbar_->tool() == capture_tool::kSelect && mode_ != drag_mode::kDraw)
        {
            painter.setPen(QPen(Qt::white, 1));
            painter.setBrush(kAccent);
            auto const center = selection_.center();
            for (auto x : {selection_.left(), center.x(), selection_.right()})
            {
                for (auto y : {selection_.top(), center.y(), selection_.bottom()})
                {
                    if (x != center.x() || y != center.y())
                    {
                        painter.drawRect(QRect(x - 3, y - 3, 6, 6));
                    }
                }
            }
        }
        paint_size(painter);
        paint_selected(painter);
    }
    if (editor_)
    {
        painter.setPen(QPen(editor_->palette().color(QPalette::Text), 1, Qt::DashLine));
        painter.setBrush(Qt::NoBrush);
        painter.drawRect(editor_->geometry().adjusted(-1, -1, 0, 0));
    }
    if (magnifier_visible())
    {
        paint_magnifier(painter);
    }
}

void capture_overlay::paint_selected(QPainter& painter) const
{
    if (selected_ < 0 || mode_ == drag_mode::kDraw)
    {
        return;
    }
    auto const& item = *annotations_[selected_];
    auto const handles = item.handles();
    painter.save();
    painter.setRenderHint(QPainter::Antialiasing, false);
    if (handles.size() != 2)
    {
        painter.setPen(QPen(kAccent, 1, Qt::DashLine));
        painter.setBrush(Qt::NoBrush);
        painter.drawRect(item.bounds().adjusted(-3, -3, 3, 3));
    }
    painter.setPen(QPen(kAccent, 1));
    painter.setBrush(Qt::white);
    for (auto const handle : handles)
    {
        painter.drawRect(QRectF(handle - QPointF(3, 3), QSizeF(6, 6)));
    }
    painter.restore();
}

void capture_overlay::paint_size(QPainter& painter) const
{
    auto font = painter.font();
    font.setPixelSize(12);
    painter.setFont(font);
    auto const text = size_text(physical(selection_));
    auto box = QFontMetrics(font).boundingRect(text).adjusted(-6, -3, 6, 3);
    box.moveTopLeft(selection_.topLeft() - QPoint(0, box.height() + 4));
    if (box.top() < 0)
    {
        box.moveTopLeft(selection_.topLeft() + QPoint(4, 4));
    }
    painter.setPen(Qt::NoPen);
    painter.setBrush(QColor(0, 0, 0, 180));
    painter.drawRoundedRect(box, 3, 3);
    painter.setPen(Qt::white);
    painter.drawText(box, Qt::AlignCenter, text);
}

void capture_overlay::paint_magnifier(QPainter& painter) const
{
    auto const side = kLensCells * kLensZoom;
    QPoint const center(static_cast<int>(cursor_.x() * ratio()), static_cast<int>(cursor_.y() * ratio()));
    auto zoom = image_.copy(center.x() - kLensCells / 2, center.y() - kLensCells / 2, kLensCells, kLensCells);
    zoom.setDevicePixelRatio(1);
    QRect lens(cursor_ + QPoint(20, 20), QSize(side, side));
    if (lens.right() >= width())
    {
        lens.moveRight(cursor_.x() - 20);
    }
    if (lens.bottom() + kLensInfo >= height())
    {
        lens.moveBottom(cursor_.y() - 20 - kLensInfo);
    }
    painter.save();
    painter.setRenderHint(QPainter::SmoothPixmapTransform, false);
    painter.drawImage(lens, zoom);
    auto const middle = kLensCells / 2 * kLensZoom;
    QColor const cross(35, 98, 200, 120);
    painter.fillRect(QRect(lens.x() + middle, lens.y(), kLensZoom, side), cross);
    painter.fillRect(QRect(lens.x(), lens.y() + middle, side, kLensZoom), cross);
    painter.setPen(QPen(Qt::white, 1));
    painter.setBrush(Qt::NoBrush);
    painter.drawRect(lens.adjusted(0, 0, -1, -1));
    QRect const info(lens.left(), lens.bottom() + 1, side, kLensInfo);
    painter.fillRect(info, QColor(0, 0, 0, 190));
    auto const color = image_.valid(center) ? image_.pixelColor(center) : QColor(Qt::black);
    auto font = painter.font();
    font.setPixelSize(11);
    painter.setFont(font);
    painter.drawText(
        info,
        Qt::AlignCenter,
        QStringLiteral("(%1, %2)\nRGB(%3, %4, %5)").arg(center.x()).arg(center.y()).arg(color.red()).arg(color.green()).arg(color.blue()));
    painter.restore();
}
