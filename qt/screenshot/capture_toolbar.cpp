#include "capture_toolbar.hpp"

#include <array>
#include <QButtonGroup>
#include <QFile>
#include <QFrame>
#include <QHBoxLayout>
#include <QPainter>
#include <QSvgRenderer>
#include <QToolButton>
#include <QVBoxLayout>

namespace
{

constexpr QSize kIconSize(20, 20);
constexpr std::array kColors{0xF5222D, 0xFA8C16, 0xFADB14, 0x52C41A, 0x1677FF, 0x722ED1, 0x000000, 0xFFFFFF};

QIcon capture_icon(QString const& name, QColor const& color)
{
    QFile file(QStringLiteral(":/capture-icons/%1.svg").arg(name));
    if (!file.open(QIODevice::ReadOnly))
    {
        return {};
    }
    auto data = file.readAll();
    data.replace("currentColor", color.name().toUtf8());
    QSvgRenderer renderer(data);
    QPixmap pixmap(kIconSize * 2);
    pixmap.setDevicePixelRatio(2);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    renderer.render(&painter, QRectF(QPointF{}, QSizeF(kIconSize)));
    return QIcon(pixmap);
}

QIcon swatch_icon(QColor const& color, qreal diameter, bool round)
{
    QPixmap pixmap(kIconSize * 2);
    pixmap.setDevicePixelRatio(2);
    pixmap.fill(Qt::transparent);
    QPainter painter(&pixmap);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(QPen(QColor(0, 0, 0, 60), 1));
    painter.setBrush(color);
    QRectF const area((kIconSize.width() - diameter) / 2, (kIconSize.height() - diameter) / 2, diameter, diameter);
    if (round)
    {
        painter.drawEllipse(area);
    }
    else
    {
        painter.drawRoundedRect(area, 2, 2);
    }
    return QIcon(pixmap);
}

QFrame* divider(QWidget* parent)
{
    auto* line = new QFrame(parent);
    line->setFixedSize(1, 20);
    line->setStyleSheet(QStringLiteral("background:#D9DDE3;"));
    return line;
}

}

capture_toolbar::capture_toolbar(QWidget* parent) : QWidget(parent), style_{QColor(kColors.front()), 1}
{
    setObjectName(QStringLiteral("captureToolbar"));
    setAttribute(Qt::WA_TranslucentBackground);
    setCursor(Qt::ArrowCursor);
    setStyleSheet(
        QStringLiteral("QToolButton { border: 0; border-radius: 4px; padding: 4px; background: transparent; color: #1F2329; }"
                       "QToolButton:hover { background: #EEF2F8; }"
                       "QToolButton:checked { background: #DCE6F7; }"
                       "QToolButton:disabled { background: transparent; }"
                       "QToolButton#captureFinish { background: #2362C8; color: #FFFFFF; padding: 4px 10px; }"
                       "QToolButton#captureFinish:hover { background: #215BBC; }"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(6, 6, 6, 6);
    layout->setSpacing(4);
    auto* tools = new QHBoxLayout;
    tools->setSpacing(2);
    layout->addLayout(tools);
    tools_ = new QButtonGroup(this);
    tools_->setExclusive(false);
    add_tool(*tools, capture_tool::kRectangle, QStringLiteral("captureRectangle"), QStringLiteral("rectangle"), QStringLiteral("矩形"));
    add_tool(*tools, capture_tool::kEllipse, QStringLiteral("captureEllipse"), QStringLiteral("ellipse"), QStringLiteral("椭圆"));
    add_tool(*tools, capture_tool::kArrow, QStringLiteral("captureArrow"), QStringLiteral("arrow"), QStringLiteral("箭头"));
    add_tool(*tools, capture_tool::kPen, QStringLiteral("capturePen"), QStringLiteral("pen"), QStringLiteral("画笔"));
    add_tool(*tools, capture_tool::kMosaic, QStringLiteral("captureMosaic"), QStringLiteral("mosaic"), QStringLiteral("马赛克"));
    add_tool(*tools, capture_tool::kText, QStringLiteral("captureText"), QStringLiteral("text"), QStringLiteral("文字"));
    tools->addWidget(divider(this));
    undo_ = add_button(*tools, QStringLiteral("captureUndo"), QStringLiteral("undo"), QStringLiteral("撤销 (Ctrl+Z)"));
    undo_->setEnabled(false);
    connect(undo_, &QToolButton::clicked, this, &capture_toolbar::undo_requested);
    connect(add_button(*tools, QStringLiteral("captureSave"), QStringLiteral("save"), QStringLiteral("保存 (Ctrl+S)")),
            &QToolButton::clicked,
            this,
            &capture_toolbar::save_requested);
    connect(add_button(*tools, QStringLiteral("captureCopy"), QStringLiteral("copy"), QStringLiteral("复制 (Ctrl+C)")),
            &QToolButton::clicked,
            this,
            &capture_toolbar::copy_requested);
    tools->addWidget(divider(this));
    connect(add_button(*tools, QStringLiteral("captureCancel"), QStringLiteral("close"), QStringLiteral("退出 (Esc)")),
            &QToolButton::clicked,
            this,
            &capture_toolbar::cancel_requested);
    auto* finish = add_button(*tools, QStringLiteral("captureFinish"), QStringLiteral("finish"), QStringLiteral("完成 (Enter)"));
    finish->setIcon(capture_icon(QStringLiteral("finish"), Qt::white));
    finish->setText(QStringLiteral("完成"));
    finish->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    connect(finish, &QToolButton::clicked, this, &capture_toolbar::finish_requested);

    style_row_ = new QWidget(this);
    auto* styles = new QHBoxLayout(style_row_);
    styles->setContentsMargins(0, 0, 0, 0);
    styles->setSpacing(2);
    sizes_ = new QButtonGroup(this);
    for (int size = 0; size < 3; ++size)
    {
        auto* button = add_button(*styles, QStringLiteral("captureSize%1").arg(size), {}, QStringLiteral("粗细"));
        button->setIcon(swatch_icon(QColor(0x1F2329), 4 + size * 3, true));
        button->setCheckable(true);
        button->setChecked(size == style_.size);
        sizes_->addButton(button, size);
    }
    connect(sizes_,
            &QButtonGroup::idClicked,
            this,
            [this](int size)
            {
                style_.size = size;
                emit style_changed(style_);
            });
    styles->addWidget(divider(style_row_));
    colors_ = new QButtonGroup(this);
    colors_->setExclusive(false);
    for (int i = 0; i < static_cast<int>(kColors.size()); ++i)
    {
        auto* button = add_button(*styles, QStringLiteral("captureColor%1").arg(i), {}, QStringLiteral("颜色"));
        button->setIcon(swatch_icon(QColor(kColors[i]), 14, false));
        button->setCheckable(true);
        button->setChecked(i == 0);
        colors_->addButton(button, i);
    }
    connect(colors_,
            &QButtonGroup::idClicked,
            this,
            [this](int i)
            {
                style_.color = QColor(kColors[i]);
                check_style();
                emit style_changed(style_);
            });
    styles->addStretch();
    layout->addWidget(style_row_);
    style_row_->hide();
}

QToolButton* capture_toolbar::add_button(QBoxLayout& row, QString const& name, QString const& icon, QString const& tip)
{
    auto* button = new QToolButton(row.parentWidget() ? row.parentWidget() : this);
    button->setObjectName(name);
    button->setToolTip(tip);
    button->setAccessibleName(tip);
    button->setFocusPolicy(Qt::NoFocus);
    button->setIconSize(kIconSize);
    if (!icon.isEmpty())
    {
        button->setIcon(capture_icon(icon, QColor(0x1F2329)));
    }
    row.addWidget(button);
    return button;
}

void capture_toolbar::add_tool(QBoxLayout& row, capture_tool tool, QString const& name, QString const& icon, QString const& tip)
{
    auto* button = add_button(row, name, icon, tip);
    button->setCheckable(true);
    tools_->addButton(button, static_cast<int>(tool));
    connect(button, &QToolButton::clicked, this, [this, tool](bool checked) { choose(checked ? tool : capture_tool::kSelect); });
}

void capture_toolbar::choose(capture_tool tool)
{
    for (auto* button : tools_->buttons())
    {
        button->setChecked(tools_->id(button) == static_cast<int>(tool));
    }
    tool_ = tool;
    editing_ = false;
    style_row_->setVisible(tool != capture_tool::kSelect);
    adjustSize();
    emit tool_changed(tool);
}

void capture_toolbar::show_style(std::optional<annotation_style> const& style)
{
    editing_ = style.has_value();
    if (style)
    {
        style_ = *style;
        check_style();
    }
    style_row_->setVisible(editing_ || tool_ != capture_tool::kSelect);
    adjustSize();
}

void capture_toolbar::check_style()
{
    sizes_->button(style_.size)->setChecked(true);
    for (auto* button : colors_->buttons())
    {
        button->setChecked(QColor(kColors[colors_->id(button)]) == style_.color);
    }
}

void capture_toolbar::set_undo_enabled(bool enabled) { undo_->setEnabled(enabled); }

void capture_toolbar::reset()
{
    if (tool_ != capture_tool::kSelect)
    {
        choose(capture_tool::kSelect);
    }
}

void capture_toolbar::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    painter.setRenderHint(QPainter::Antialiasing);
    painter.setPen(QPen(QColor(0, 0, 0, 40), 1));
    painter.setBrush(QColor(0xFFFFFF));
    painter.drawRoundedRect(QRectF(rect()).adjusted(0.5, 0.5, -0.5, -0.5), 6, 6);
}
