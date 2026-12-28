#ifndef CHAT_QT_SCREENSHOT_CAPTURE_TOOLBAR_HPP
#define CHAT_QT_SCREENSHOT_CAPTURE_TOOLBAR_HPP

#include "annotation.hpp"

#include <optional>
#include <QWidget>

class QBoxLayout;
class QButtonGroup;
class QToolButton;

class capture_toolbar final : public QWidget
{
    Q_OBJECT

   public:
    explicit capture_toolbar(QWidget* parent);
    capture_tool tool() const { return tool_; }
    annotation_style const& style() const { return style_; }
    void set_undo_enabled(bool enabled);
    void reset();
    void show_style(std::optional<annotation_style> const& style);

   signals:
    void tool_changed(capture_tool tool);
    void style_changed(annotation_style const& style);
    void undo_requested();
    void save_requested();
    void copy_requested();
    void cancel_requested();
    void finish_requested();

   protected:
    void paintEvent(QPaintEvent* event) override;

   private:
    QToolButton* add_button(QBoxLayout& row, QString const& name, QString const& icon, QString const& tip);
    void add_tool(QBoxLayout& row, capture_tool tool, QString const& name, QString const& icon, QString const& tip);
    void choose(capture_tool tool);
    void check_style();

    QButtonGroup* tools_ = nullptr;
    QButtonGroup* sizes_ = nullptr;
    QButtonGroup* colors_ = nullptr;
    QWidget* style_row_ = nullptr;
    QToolButton* undo_ = nullptr;
    capture_tool tool_ = capture_tool::kSelect;
    bool editing_ = false;
    annotation_style style_;
};

#endif
