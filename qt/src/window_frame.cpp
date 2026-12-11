#include "window_frame.hpp"

#include <QMouseEvent>
#include <QRegion>
#include <QStackedWidget>
#include <QStyle>
#include <QVBoxLayout>
#include <QWindow>

#include "theme.hpp"
#include "title_bar.hpp"

namespace
{

class resize_grip final : public QWidget
{
   public:
    resize_grip(QWidget* parent, Qt::Edges edges) : QWidget(parent), edges_(edges)
    {
        setObjectName(QStringLiteral("windowResizeGrip"));
        auto const diagonal_down = edges == (Qt::LeftEdge | Qt::TopEdge) || edges == (Qt::RightEdge | Qt::BottomEdge);
        auto const diagonal_up = edges == (Qt::RightEdge | Qt::TopEdge) || edges == (Qt::LeftEdge | Qt::BottomEdge);
        setCursor(diagonal_down                            ? Qt::SizeFDiagCursor
                  : diagonal_up                            ? Qt::SizeBDiagCursor
                  : edges & (Qt::LeftEdge | Qt::RightEdge) ? Qt::SizeHorCursor
                                                           : Qt::SizeVerCursor);
    }
    Qt::Edges edges() const { return edges_; }

   protected:
    void mousePressEvent(QMouseEvent* event) override
    {
        if (event->button() == Qt::LeftButton && window()->windowHandle())
        {
            window()->windowHandle()->startSystemResize(edges_);
            event->accept();
            return;
        }
        QWidget::mousePressEvent(event);
    }

   private:
    Qt::Edges edges_;
};

}

bool native_window_frame()
{
#if defined(Q_OS_MACOS)
    return true;
#else
    return false;
#endif
}

window_frame::window_frame(QWidget* parent) : QWidget(parent)
{
    setObjectName(QStringLiteral("windowFrame"));
    setAttribute(Qt::WA_StyledBackground);
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    if (!native_window_frame())
    {
        for (auto const edges : {Qt::Edges(Qt::LeftEdge),
                                 Qt::Edges(Qt::RightEdge),
                                 Qt::Edges(Qt::TopEdge),
                                 Qt::Edges(Qt::BottomEdge),
                                 Qt::LeftEdge | Qt::TopEdge,
                                 Qt::RightEdge | Qt::TopEdge,
                                 Qt::LeftEdge | Qt::BottomEdge,
                                 Qt::RightEdge | Qt::BottomEdge})
        {
            grips_.push_back(new resize_grip(this, edges));
        }
        title_ = new title_bar(this);
        layout->addWidget(title_);
    }
    pages_ = new QStackedWidget(this);
    layout->addWidget(pages_, 1);
}

void window_frame::apply_state(bool chatting, bool resizable)
{
    if (title_)
    {
        title_->set_title_visible(chatting);
        title_->set_maximizable(chatting);
    }
    for (auto* grip : grips_)
    {
        grip->setVisible(resizable);
    }
    place_resize_grips();
    for (auto* widget : {static_cast<QWidget*>(this), static_cast<QWidget*>(title_)})
    {
        if (!widget)
        {
            continue;
        }
        widget->setProperty("login", !chatting);
        widget->style()->unpolish(widget);
        widget->style()->polish(widget);
    }
}

void window_frame::resizeEvent(QResizeEvent* event)
{
    QWidget::resizeEvent(event);
    place_resize_grips();
}

void window_frame::place_resize_grips()
{
    auto const border = chat_theme::kWindowResizeBorder;
    auto const corner = chat_theme::kWindowRadius + border;
    auto const total_width = width();
    auto const total_height = height();
    for (auto* grip : grips_)
    {
        auto const edges = static_cast<resize_grip*>(grip)->edges();
        auto const left = edges.testFlag(Qt::LeftEdge);
        auto const right = edges.testFlag(Qt::RightEdge);
        auto const top = edges.testFlag(Qt::TopEdge);
        auto const bottom = edges.testFlag(Qt::BottomEdge);
        auto const horizontal = left || right;
        auto const vertical = top || bottom;
        auto const diagonal = horizontal && vertical;
        auto const depth = diagonal ? corner : border;
        auto const x = left ? 0 : right ? total_width - depth : corner;
        auto const y = top ? 0 : bottom ? total_height - depth : corner;
        auto const w = horizontal ? depth : total_width - 2 * corner;
        auto const h = vertical ? depth : total_height - 2 * corner;
        grip->setGeometry(x, y, w, h);
        if (diagonal)
        {
            auto const edge_x = left ? 0 : corner - border;
            auto const edge_y = top ? 0 : corner - border;
            grip->setMask(QRegion(edge_x, 0, border, corner) | QRegion(0, edge_y, corner, border));
        }
        grip->raise();
    }
}
