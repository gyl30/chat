#include "capture_overlay.hpp"
#include "capture_session.hpp"
#include "capture_toolbar.hpp"
#include "screen_capture.hpp"

#include <QApplication>
#include <QClipboard>
#include <QDir>
#include <QElapsedTimer>
#include <QFileDialog>
#include <QKeyEvent>
#include <QLineEdit>
#include <QMouseEvent>
#include <QScreen>
#include <QTemporaryDir>
#include <QTimer>
#include <QToolButton>
#include <algorithm>
#include <cassert>
#include <iostream>
#include <optional>

namespace
{

QColor pattern(int x, int y) { return QColor(x % 256, y % 256, (x / 256 + y / 256) * 40 % 256); }

screen_shot make_shot(qreal ratio)
{
    auto* screen = QGuiApplication::primaryScreen();
    auto const size = (QSizeF(screen->geometry().size()) * ratio).toSize();
    QImage image(size, QImage::Format_RGB32);
    for (int y = 0; y < image.height(); ++y)
    {
        for (int x = 0; x < image.width(); ++x)
        {
            image.setPixelColor(x, y, pattern(x, y));
        }
    }
    image.setDevicePixelRatio(ratio);
    return {screen, image};
}

void wait_until(auto const& done)
{
    QElapsedTimer timer;
    timer.start();
    while (!done() && timer.elapsed() < 5000)
    {
        QApplication::processEvents(QEventLoop::AllEvents, 20);
    }
    assert(done());
}

void mouse(QWidget& target, QEvent::Type type, QPoint point, Qt::MouseButton button = Qt::LeftButton)
{
    auto const buttons = type == QEvent::MouseButtonRelease ? Qt::MouseButtons{} : Qt::MouseButtons(button);
    QMouseEvent event(type, QPointF(point), QPointF(target.mapToGlobal(point)), button, buttons, Qt::NoModifier);
    QApplication::sendEvent(&target, &event);
}

void drag(QWidget& target, QPoint from, QPoint to)
{
    mouse(target, QEvent::MouseButtonPress, from);
    mouse(target, QEvent::MouseMove, (from + to) / 2);
    mouse(target, QEvent::MouseMove, to);
    mouse(target, QEvent::MouseButtonRelease, to);
}

void click(QWidget& target, QPoint point, Qt::MouseButton button = Qt::LeftButton)
{
    mouse(target, QEvent::MouseButtonPress, point, button);
    mouse(target, QEvent::MouseButtonRelease, point, button);
}

void key(QWidget& target, int code, Qt::KeyboardModifiers modifiers = Qt::NoModifier, QString const& text = {})
{
    QKeyEvent press(QEvent::KeyPress, code, modifiers, text);
    QApplication::sendEvent(&target, &press);
}

void tool(capture_overlay& overlay, char const* name) { overlay.findChild<QToolButton*>(name)->click(); }

struct harness
{
    explicit harness(QList<screen_shot> shots) : session(std::move(shots))
    {
        QObject::connect(&session, &capture_session::captured, [this](QImage image) { result = std::move(image); });
        QObject::connect(&session, &capture_session::closed, [this] { closed = true; });
        session.show();
        QApplication::processEvents();
    }

    capture_overlay& overlay(std::size_t index = 0) { return *session.overlays_.at(index); }

    capture_session session;
    std::optional<QImage> result;
    bool closed = false;
};

void check_selection(qreal ratio)
{
    harness run({make_shot(ratio)});
    auto& overlay = run.overlay();
    assert(overlay.isVisible() && !overlay.has_selection());
    drag(overlay, {100, 100}, {300, 250});
    assert(overlay.selection() == QRect(QPoint(100, 100), QPoint(300, 250)));
    auto* toolbar = overlay.findChild<capture_toolbar*>();
    assert(toolbar->isVisible() && toolbar->y() > overlay.selection().bottom());
    assert(toolbar->x() == std::max(0, overlay.selection().right() + 1 - toolbar->width()));
    key(overlay, Qt::Key_Return);
    assert(run.result && run.closed && !overlay.isVisible());
    auto const size = (QSizeF(201, 151) * ratio).toSize();
    assert(run.result->size() == size && run.result->devicePixelRatio() == 1);
    auto const origin = (QPointF(100, 100) * ratio).toPoint();
    assert(run.result->pixelColor(0, 0) == pattern(origin.x(), origin.y()));
    assert(run.result->pixelColor(size.width() - 1, size.height() - 1) == pattern(origin.x() + size.width() - 1, origin.y() + size.height() - 1));
}

void check_whole_screen_and_double_click()
{
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    click(overlay, {50, 50});
    assert(overlay.selection() == overlay.rect());
    auto* toolbar = overlay.findChild<capture_toolbar*>();
    assert(toolbar->isVisible() && overlay.rect().contains(toolbar->geometry()));
    mouse(overlay, QEvent::MouseButtonDblClick, {60, 60});
    assert(run.result && run.result->size() == overlay.size());
}

void check_adjust()
{
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {299, 199});
    drag(overlay, {299, 199}, {349, 219});
    assert(overlay.selection() == QRect(QPoint(100, 100), QPoint(349, 219)));
    drag(overlay, {100, 150}, {80, 150});
    assert(overlay.selection().left() == 80 && overlay.selection().right() == 349);
    drag(overlay, {150, 150}, {160, 170});
    assert(overlay.selection().topLeft() == QPoint(90, 120) && overlay.selection().size() == QSize(270, 120));
    drag(overlay, {150, 150}, {-500, -500});
    assert(overlay.selection().topLeft() == QPoint(0, 0) && overlay.selection().size() == QSize(270, 120));
    drag(overlay, {400, 400}, {500, 500});
    assert(overlay.selection().topLeft() == QPoint(0, 0));
    drag(overlay, {overlay.width() - 300, overlay.height() - 60}, {overlay.width() - 10, overlay.height() - 10});
    assert(overlay.selection().topLeft() == QPoint(0, 0));
    key(overlay, Qt::Key_Escape);
    assert(run.closed && !run.result);
}

void check_shapes()
{
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {399, 299});
    tool(overlay, "captureRectangle");
    assert(overlay.findChild<capture_toolbar*>()->tool() == capture_tool::kRectangle);
    assert(overlay.findChild<QWidget*>("captureSize0")->isVisible());
    drag(overlay, {150, 150}, {250, 220});
    drag(overlay, {500, 500}, {550, 550});
    assert(overlay.annotations_.size() == 1);
    auto image = overlay.rendered();
    assert(image.pixelColor(50, 80) == QColor(0xF5222D));
    assert(image.pixelColor(100, 80) == pattern(200, 180));
    click(overlay, {380, 280});
    assert(overlay.selected_ < 0 && overlay.annotations_.size() == 1);
    tool(overlay, "captureColor4");
    tool(overlay, "captureSize2");
    tool(overlay, "captureArrow");
    drag(overlay, {120, 260}, {300, 260});
    tool(overlay, "capturePen");
    drag(overlay, {110, 110}, {130, 130});
    tool(overlay, "captureEllipse");
    drag(overlay, {300, 120}, {380, 200});
    assert(overlay.annotations_.size() == 4);
    image = overlay.rendered();
    assert(image.pixelColor(100, 160) == QColor(0x1677FF));
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(overlay.annotations_.size() == 1);
    overlay.findChild<QToolButton*>("captureUndo")->click();
    assert(overlay.annotations_.empty() && !overlay.findChild<QToolButton*>("captureUndo")->isEnabled());
    assert(overlay.rendered().pixelColor(50, 80) == pattern(150, 180));
    tool(overlay, "captureEllipse");
    assert(overlay.findChild<capture_toolbar*>()->tool() == capture_tool::kSelect && !overlay.findChild<QWidget*>("captureSize0")->isVisible());
}

void check_edit()
{
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {499, 399});
    tool(overlay, "captureRectangle");
    drag(overlay, {150, 150}, {250, 220});
    auto bounds = [&](std::size_t index = 0) { return overlay.annotations_.at(index)->bounds(); };
    assert(overlay.selected_ == 0 && bounds() == QRectF(QPointF(150, 150), QPointF(250, 220)));
    drag(overlay, {150, 170}, {170, 190});
    assert(overlay.annotations_.size() == 1 && bounds() == QRectF(QPointF(170, 170), QPointF(270, 240)));
    drag(overlay, {270, 240}, {320, 300});
    assert(bounds() == QRectF(QPointF(170, 170), QPointF(320, 300)));
    assert(overlay.rendered().pixelColor(220, 135) == QColor(0xF5222D));
    tool(overlay, "captureColor4");
    tool(overlay, "captureSize2");
    assert(overlay.annotations_[0]->style().color == QColor(0x1677FF) && overlay.annotations_[0]->style().size == 2);
    assert(overlay.rendered().pixelColor(220, 135) == QColor(0x1677FF));
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(overlay.annotations_[0]->style().color == QColor(0xF5222D) && overlay.annotations_[0]->style().size == 1);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(bounds() == QRectF(QPointF(170, 170), QPointF(270, 240)));
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(bounds() == QRectF(QPointF(150, 150), QPointF(250, 220)) && overlay.selected_ < 0);

    tool(overlay, "captureArrow");
    drag(overlay, {300, 350}, {450, 350});
    assert(overlay.selected_ == 1);
    drag(overlay, {450, 350}, {450, 250});
    assert(bounds(1) == QRectF(QPointF(300, 250), QPointF(450, 350)));
    key(overlay, Qt::Key_Delete);
    assert(overlay.annotations_.size() == 1 && overlay.selected_ < 0);

    tool(overlay, "captureText");
    click(overlay, {300, 150});
    key(*overlay.editor_, Qt::Key_unknown, Qt::NoModifier, QStringLiteral("旧文字"));
    key(*overlay.editor_, Qt::Key_Return);
    auto text = [&] { return dynamic_cast<text_annotation const*>(overlay.annotations_.at(1).get()); };
    assert(text() && text()->text() == QStringLiteral("旧文字"));
    auto const baseline = text()->baseline();
    auto const original = text()->font().pixelSize();
    assert(original == text_pixel_size(2));
    mouse(overlay, QEvent::MouseButtonDblClick, text()->bounds().center().toPoint());
    assert(overlay.editor_ && overlay.editing_ == 1 && overlay.editor_->text() == QStringLiteral("旧文字"));
    assert(QPointF(overlay.editor_->pos()) + QPointF(2, overlay.editor_baseline_) == baseline);
    overlay.editor_->selectAll();
    key(*overlay.editor_, Qt::Key_unknown, Qt::NoModifier, QStringLiteral("新文字"));
    tool(overlay, "captureSize0");
    key(*overlay.editor_, Qt::Key_Return);
    assert(overlay.annotations_.size() == 2 && text()->text() == QStringLiteral("新文字"));
    assert(text()->font().pixelSize() == text_pixel_size(0) && text()->baseline() == baseline);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(text()->text() == QStringLiteral("旧文字") && text()->font().pixelSize() == original);
    click(overlay, text()->bounds().center().toPoint());
    assert(overlay.selected_ == 1 && !overlay.editor_);
    tool(overlay, "captureSize1");
    assert(text()->font().pixelSize() == text_pixel_size(1));
    drag(overlay, text()->bounds().center().toPoint(), text()->bounds().center().toPoint() + QPoint(0, 40));
    assert(text()->baseline() == baseline + QPointF(0, 40));
    assert(text()->handles().size() == 4);
    auto const before = text()->bounds();
    auto const corner = text()->handles()[2].toPoint();
    drag(overlay, corner, corner + QPoint(static_cast<int>(before.width()), static_cast<int>(before.height())));
    auto const grown = text()->bounds();
    assert(text()->font().pixelSize() >= text_pixel_size(1) * 19 / 10 && text()->font().pixelSize() <= text_pixel_size(1) * 21 / 10);
    assert(std::abs(grown.left() - before.left()) < 1 && std::abs(grown.top() - before.top()) < 1);
    auto const top_left = text()->handles()[0].toPoint();
    drag(overlay, top_left, top_left + QPoint(static_cast<int>(grown.width() / 2), static_cast<int>(grown.height() / 2)));
    auto const shrunk = text()->bounds();
    assert(std::abs(shrunk.right() - grown.right()) < 1 && std::abs(shrunk.bottom() - grown.bottom()) < 1);
    assert(text()->font().pixelSize() < text_pixel_size(1) * 12 / 10);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    key(overlay, Qt::Key_Z, Qt::ControlModifier);
    assert(text()->font().pixelSize() == text_pixel_size(1) && text()->bounds() == before);
    mouse(overlay, QEvent::MouseButtonDblClick, before.center().toPoint());
    assert(overlay.editor_ && overlay.editor_->font().pixelSize() == text_pixel_size(1));
    overlay.findChild<QToolButton*>("captureUndo")->click();
    assert(!overlay.editor_);
    key(overlay, Qt::Key_Escape);
    assert(run.closed && !run.result);
}

void check_mosaic()
{
    harness run({make_shot(2)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {399, 299});
    tool(overlay, "captureMosaic");
    drag(overlay, {120, 120}, {200, 200});
    auto const image = overlay.rendered();
    auto const block = image.pixelColor(60, 60);
    assert(image.pixelColor(61, 61) == block && image.pixelColor(60, 63) == block);
    assert(image.pixelColor(500, 300) == pattern(700, 500));
}

void check_text()
{
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {399, 299});
    tool(overlay, "captureText");
    click(overlay, {150, 150});
    auto* editor = overlay.editor_;
    assert(editor && editor->isVisible());
    key(*editor, Qt::Key_unknown, Qt::NoModifier, QStringLiteral("截图标注"));
    assert(editor->text() == QStringLiteral("截图标注") && editor->width() > 40);
    key(*editor, Qt::Key_Return);
    assert(overlay.annotations_.size() == 1 && !overlay.editor_ && !run.closed);
    auto const image = overlay.rendered();
    auto changed = 0;
    for (int y = 40; y < 62; ++y)
    {
        for (int x = 50; x < 110; ++x)
        {
            changed += image.pixelColor(x, y) != pattern(x + 100, y + 100);
        }
    }
    assert(changed > 30);
    click(overlay, {200, 200});
    editor = overlay.editor_;
    key(*editor, Qt::Key_unknown, Qt::NoModifier, QStringLiteral("取消"));
    key(*editor, Qt::Key_Escape);
    assert(!overlay.editor_ && overlay.annotations_.size() == 1 && !run.closed);
    click(overlay, {220, 220});
    editor = overlay.editor_;
    key(*editor, Qt::Key_unknown, Qt::NoModifier, QStringLiteral("随完成提交"));
    overlay.findChild<QToolButton*>("captureFinish")->click();
    assert(run.result && overlay.annotations_.size() == 2);
}

void check_right_click_and_screens()
{
    harness run({make_shot(1), make_shot(1)});
    auto& first = run.overlay(0);
    auto& second = run.overlay(1);
    drag(first, {100, 100}, {200, 200});
    assert(second.locked_);
    drag(second, {100, 100}, {200, 200});
    assert(!second.has_selection());
    click(second, {10, 10}, Qt::RightButton);
    assert(!run.closed);
    click(first, {10, 10}, Qt::RightButton);
    assert(!first.has_selection() && !second.locked_ && !run.closed);
    drag(second, {100, 100}, {200, 200});
    assert(second.has_selection() && first.locked_);
    click(second, {10, 10}, Qt::RightButton);
    click(second, {10, 10}, Qt::RightButton);
    assert(run.closed && !run.result);
}

void check_copy_and_save()
{
    {
        harness run({make_shot(1)});
        auto& overlay = run.overlay();
        drag(overlay, {100, 100}, {199, 149});
        key(overlay, Qt::Key_C, Qt::ControlModifier);
        assert(run.closed && !run.result);
        assert(QGuiApplication::clipboard()->image().size() == QSize(100, 50));
    }
    QTemporaryDir folder;
    auto const path = QDir(folder.path()).filePath(QStringLiteral("截图.png"));
    harness run({make_shot(1)});
    auto& overlay = run.overlay();
    drag(overlay, {100, 100}, {179, 139});
    QTimer::singleShot(0,
                       [&]
                       {
                           auto* dialog = qobject_cast<QFileDialog*>(QApplication::activeModalWidget());
                           assert(dialog && dialog->selectedFiles().value(0).endsWith(".png"));
                           dialog->reject();
                       });
    overlay.findChild<QToolButton*>("captureSave")->click();
    assert(!run.closed && overlay.isVisible());
    QTimer::singleShot(0,
                       [&]
                       {
                           auto* dialog = qobject_cast<QFileDialog*>(QApplication::activeModalWidget());
                           dialog->selectFile(path);
                           dialog->accept();
                       });
    key(overlay, Qt::Key_S, Qt::ControlModifier);
    assert(run.closed && !run.result && QImage(path).size() == QSize(80, 40));
}

void check_grabber()
{
    screen_capture capture;
    bool closed = false;
    bool failed = false;
    QObject::connect(&capture, &screen_capture::failed, [&] { failed = true; });
    QObject::connect(&capture, &screen_capture::closed, [&] { closed = true; });
    capture.start();
    wait_until([&] { return closed || capture.session_; });
    if (capture.session_)
    {
        auto& overlay = *capture.session_->overlays_.front();
        assert(overlay.isVisible() && overlay.image_.size() == (QSizeF(overlay.size()) * overlay.ratio()).toSize());
        key(overlay, Qt::Key_Escape);
        assert(closed && !failed);
        return;
    }
    assert(failed);
}

}

int main(int argc, char** argv)
{
    QApplication app(argc, argv);
    QCoreApplication::setOrganizationName("acceptance");
    QCoreApplication::setApplicationName("screen-capture");
    check_selection(1);
    check_selection(2);
    check_whole_screen_and_double_click();
    check_adjust();
    check_shapes();
    check_edit();
    check_mosaic();
    check_text();
    check_right_click_and_screens();
    check_copy_and_save();
    check_grabber();
    std::cout << "PASS screen capture selection, adjustment, annotations, re-editing, undo, screens, copy, save and grabbing\n";
    return 0;
}
