#include "theme.hpp"

#include "popup_layer.hpp"
#include "theme_manager.hpp"
#include <QAbstractButton>
#include <QAccessibleObject>
#include <QAction>
#include <QApplication>
#include <QLayout>
#include <QGraphicsEffect>
#include <QHBoxLayout>
#include <QInputDialog>
#include <QLineEdit>
#include <QMouseEvent>
#include <QMenu>
#include <QPainter>
#include <QPainterPath>
#include <QToolButton>
#include <QWindow>
#include "icons.hpp"
#include <QMessageBox>
#include <QPushButton>
#include <QStyle>
#include <algorithm>
#include <utility>
#if defined(CHAT_HAVE_XCB) && QT_CONFIG(xcb)
#include <QScopedPointer>
#include <xcb/xcb.h>
#endif

class accessible_feedback_notification final : public QAccessibleObject
{
   public:
    explicit accessible_feedback_notification(QObject* notification) : QAccessibleObject(notification) {}

    QAccessibleInterface* parent() const override { return QAccessible::queryAccessibleInterface(qApp); }

    QAccessibleInterface* child(int) const override { return nullptr; }
    int childCount() const override { return 0; }
    int indexOfChild(QAccessibleInterface const*) const override { return -1; }
    QAccessible::Role role() const override { return QAccessible::Notification; }

    QAccessible::State state() const override
    {
        QAccessible::State result;
        result.invisible = !static_cast<QLabel*>(object()->parent())->isVisible();
        result.readOnly = true;
        return result;
    }

    QString text(QAccessible::Text type) const override
    {
        if (type == QAccessible::Name)
        {
            return static_cast<QLabel*>(object()->parent())->text();
        }
        return {};
    }
};

feedback_label::feedback_label(QWidget* parent) : QLabel(parent), notification_(this)
{
    notification_.setObjectName(QStringLiteral("feedbackNotification"));
    QAccessible::registerAccessibleInterface(new accessible_feedback_notification(&notification_));
}

void feedback_label::mark_error(bool error)
{
    setProperty("error", error);
    style()->unpolish(this);
    style()->polish(this);
}

void feedback_label::show_status(QString message)
{
    mark_error(false);
    setText(std::move(message));
}

void feedback_label::show_error(QString message)
{
    mark_error(!message.isEmpty());
    setText(std::move(message));
    if (isVisible() && !text().isEmpty())
    {
        QAccessibleEvent event(&notification_, QAccessible::ObjectShow);
        QAccessible::updateAccessibility(&event);
    }
}

namespace
{
class draggable_title final : public QLabel
{
   public:
    using QLabel::QLabel;

   protected:
    void mousePressEvent(QMouseEvent* event) override
    {
        if (event->button() == Qt::LeftButton && window()->windowHandle()->startSystemMove())
        {
            event->accept();
            return;
        }
        QLabel::mousePressEvent(event);
    }
};
}

QWidget* popup_title_bar(QDialog& dialog)
{
    auto* bar = new QWidget(&dialog);
    bar->setObjectName(QStringLiteral("popupTitleBar"));
    bar->setAttribute(Qt::WA_StyledBackground);
    return bar;
}

void add_title(QHBoxLayout& row, QLabel& title)
{
    row.addSpacerItem(new QSpacerItem(0, 0, QSizePolicy::Fixed, QSizePolicy::Minimum));
    row.addWidget(&title, 1);
    row.addSpacerItem(new QSpacerItem(0, 0, QSizePolicy::Expanding, QSizePolicy::Minimum));
}

void insert_before_title(QHBoxLayout& row, QLabel& title, QWidget& widget) { row.insertWidget(row.indexOf(&title) - 1, &widget); }

void arrange_title_row(QHBoxLayout& row, QLabel& title, QWidget& close, QSizePolicy::Policy left_policy)
{
    auto const& bar = chat_theme::metrics().title_bar;
    row.removeWidget(&close);
    row.insertWidget(bar.close_left ? 0 : row.count(), &close);
    auto const index = row.indexOf(&title);
    row.itemAt(index - 1)->spacerItem()->changeSize(0, 0, bar.center_title ? QSizePolicy::Expanding : QSizePolicy::Fixed, QSizePolicy::Minimum);
    row.setStretch(index, bar.center_title ? 0 : 1);
    title.setSizePolicy(bar.center_title ? QSizePolicy::Maximum : left_policy, QSizePolicy::Preferred);
    title.setMinimumWidth(bar.center_title ? 1 : 0);
    row.invalidate();
}

void set_dialog_title(QLabel& label, QString const& text)
{
    label.setText(text);
    auto const empty = text.isEmpty();
    if (label.property("empty").isValid() && label.property("empty").toBool() == empty)
    {
        return;
    }
    label.setProperty("empty", empty);
    label.style()->unpolish(&label);
    label.style()->polish(&label);
}

QLabel* dialog_title(QDialog& dialog, QString title)
{
    auto* label = new draggable_title({}, &dialog);
    label->setTextFormat(Qt::PlainText);
    label->setObjectName(QStringLiteral("dialogTitle"));
    label->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    set_dialog_title(*label, title);
    return label;
}

namespace
{
bool has_x11_compositor()
{
#if defined(CHAT_HAVE_XCB) && QT_CONFIG(xcb)
    auto* x11 = qApp->nativeInterface<QNativeInterface::QX11Application>();
    auto* connection = x11->connection();
    auto const display = qgetenv("DISPLAY");
    auto const suffix = display.indexOf('.', display.lastIndexOf(':') + 1);
    auto const screen = suffix < 0 ? 0 : display.mid(suffix + 1).toInt();
    auto const selection = QByteArrayLiteral("_NET_WM_CM_S") + QByteArray::number(screen);
    auto const cookie = xcb_intern_atom(connection, 1, selection.size(), selection.constData());
    QScopedPointer<xcb_intern_atom_reply_t, QScopedPointerPodDeleter> const atom(xcb_intern_atom_reply(connection, cookie, nullptr));
    if (!atom || atom->atom == XCB_ATOM_NONE)
    {
        return false;
    }
    QScopedPointer<xcb_get_selection_owner_reply_t, QScopedPointerPodDeleter> const owner(
        xcb_get_selection_owner_reply(connection, xcb_get_selection_owner(connection, atom->atom), nullptr));
    return owner && owner->owner != XCB_WINDOW_NONE;
#else
    return false;
#endif
}

class rounded_window_effect final : public QGraphicsEffect
{
   public:
    explicit rounded_window_effect(int radius) : radius_(radius) {}

   private:
    void draw(QPainter* painter) override
    {
        QPoint offset;
        auto pixmap = sourcePixmap(Qt::LogicalCoordinates, &offset, NoPad);
        if (pixmap.isNull())
        {
            return;
        }
        {
            QPainter surface(&pixmap);
            auto const rect = QRectF(QPointF{}, pixmap.deviceIndependentSize());
            surface.setCompositionMode(QPainter::CompositionMode_DestinationOver);
            surface.fillRect(rect, themed("panel"));
            QPainterPath corners;
            corners.addRect(rect);
            corners.addRoundedRect(rect, radius_, radius_);
            surface.setRenderHint(QPainter::Antialiasing);
            surface.setCompositionMode(QPainter::CompositionMode_DestinationOut);
            surface.fillPath(corners, Qt::black);
        }
        painter->save();
        painter->setCompositionMode(QPainter::CompositionMode_Source);
        painter->drawPixmap(offset, pixmap);
        painter->restore();
    }

    int radius_;
};

class window_shape final : public QObject
{
   public:
    window_shape(QWidget& window, int radius) : QObject(&window), window_(window), radius_(radius)
    {
        if (has_x11_compositor())
        {
            window_.setAttribute(Qt::WA_TranslucentBackground);
            effect_ = new rounded_window_effect(radius_);
            window_.setGraphicsEffect(effect_);
        }
        window_.installEventFilter(this);
    }

   private:
    bool eventFilter(QObject*, QEvent* event) override
    {
        switch (event->type())
        {
            case QEvent::Show:
            case QEvent::Resize:
            case QEvent::WindowStateChange:
            {
                auto const rounded = !window_.isMaximized() && !window_.isFullScreen();
                if (effect_)
                {
                    effect_->setEnabled(rounded);
                }
                else if (rounded)
                {
                    QPainterPath outline;
                    outline.addRoundedRect(QRectF(window_.rect()), radius_, radius_);
                    window_.setMask(QRegion(outline.toFillPolygon().toPolygon()));
                }
                else
                {
                    window_.clearMask();
                }
                break;
            }
            default:
                break;
        }
        return false;
    }

    QWidget& window_;
    int radius_;
    rounded_window_effect* effect_ = nullptr;
};

void shadow_menu(QMenu& menu)
{
    if (menu.property("shadowed").toBool())
    {
        return;
    }
    menu.setWindowFlags(menu.windowFlags() | Qt::FramelessWindowHint | Qt::NoDropShadowWindowHint);
    menu.setAttribute(Qt::WA_TranslucentBackground);
    menu.setProperty("shadowed", true);
    menu.style()->unpolish(&menu);
    menu.style()->polish(&menu);
    auto* shadow = new QGraphicsDropShadowEffect(&menu);
    shadow->setBlurRadius(chat_theme::metrics().popup.menu_shadow_blur);
    shadow->setOffset(0, chat_theme::metrics().popup.menu_shadow_offset);
    shadow->setColor(themed("shadow", "window_shadow"));
    menu.setGraphicsEffect(shadow);
}

class popup_shapes final : public QObject
{
   public:
    using QObject::QObject;

   private:
    bool eventFilter(QObject* object, QEvent* event) override
    {
        if (event->type() == QEvent::Polish)
        {
            if (auto* popup = qobject_cast<QWidget*>(object); popup && (popup->windowType() == Qt::Popup || popup->windowType() == Qt::ToolTip))
            {
                if (auto* menu = qobject_cast<QMenu*>(popup); menu && has_x11_compositor())
                {
                    shadow_menu(*menu);
                    return false;
                }
                auto const compact = popup->windowType() == Qt::ToolTip || qobject_cast<QMenu*>(popup);
                round_window(*popup, compact ? chat_theme::metrics().radius.menu : chat_theme::metrics().radius.popup);
            }
        }
        return false;
    }
};

bool supports_window_shape() { return QGuiApplication::platformName() == QStringLiteral("xcb"); }
}

void round_window(QWidget& window, int radius)
{
    if (supports_window_shape())
    {
        new window_shape(window, radius);
    }
}

void round_popups()
{
    if (supports_window_shape())
    {
        qApp->installEventFilter(new popup_shapes(qApp));
    }
}

int list_dialog_height(QWidget const& anchor)
{
    auto const* main = anchor.window();
    while (main->parentWidget())
    {
        main = main->parentWidget()->window();
    }
    return std::clamp(main->height() * 4 / 5, chat_theme::metrics().dialog.list_min_height, chat_theme::metrics().dialog.list_max_height);
}

void dock_popup(QDialog& dialog)
{
    if (auto* layer = popup_layer::find(dialog))
    {
        layer->present(dialog);
    }
    else
    {
        round_window(dialog, chat_theme::metrics().radius.dialog);
    }
}

QHBoxLayout* frame_dialog(QDialog& dialog, bool resizable)
{
    dialog.setWindowFlag(Qt::FramelessWindowHint);
    dialog.setProperty("chatPopup", true);
    auto* bar = popup_title_bar(dialog);
    auto* row = new QHBoxLayout(bar);
    auto* title = dialog_title(dialog, dialog.windowTitle());
    add_title(*row, *title);
    QObject::connect(&dialog, &QWidget::windowTitleChanged, title, [title](QString const& text) { set_dialog_title(*title, text); });
    auto* close = new QToolButton(bar);
    close->setObjectName(QStringLiteral("popupCloseButton"));
    close->setAccessibleName(QStringLiteral("关闭"));
    close->setToolTip(QStringLiteral("关闭"));
    close->setAutoRaise(true);
    close->setFocusPolicy(Qt::TabFocus);
    row->addWidget(close);
    auto refresh = [row, title, close]
    {
        auto const& sizes = chat_theme::metrics();
        arrange_title_row(*row, *title, *close, QSizePolicy::Ignored);
        row->setContentsMargins(sizes.dialog.title_margins);
        close->setFixedSize(sizes.dialog.close_button, sizes.dialog.close_button);
        close->setIconSize(sizes.icon.action_size());
        close->setIcon(svg_icon(u"close", themed("popup_title_icon"), sizes.icon.action_size()));
    };
    refresh();
    QObject::connect(&theme_manager::instance(), &theme_manager::changed, close, refresh);
    QObject::connect(close, &QToolButton::clicked, &dialog, &QWidget::close);
    dialog.layout()->setMenuBar(bar);
    dialog.setSizeGripEnabled(resizable);
    dock_popup(dialog);
    if (!qobject_cast<QMessageBox*>(&dialog) && !qobject_cast<QInputDialog*>(&dialog))
    {
        dialog.setFocus(Qt::OtherFocusReason);
    }
    return row;
}

void style_search_field(QLineEdit& field)
{
    field.setProperty("searchField", true);
    auto* search = field.addAction(QIcon{}, QLineEdit::LeadingPosition);
    auto recolor = [search] { search->setIcon(svg_icon(u"search", themed("text_muted"), {18, 18})); };
    recolor();
    QObject::connect(&theme_manager::instance(), &theme_manager::changed, search, recolor);
}

QString prompt_text(QWidget* parent, QString const& title, QString const& label, QString const& initial, bool& accepted, bool multiline)
{
    QInputDialog dialog(parent);
    dialog.setWindowTitle(title);
    dialog.setOption(QInputDialog::UsePlainTextEditForTextInput, multiline);
    dialog.setLabelText(label);
    dialog.setTextValue(initial);
    dialog.setOkButtonText(QStringLiteral("确定"));
    dialog.setCancelButtonText(QStringLiteral("取消"));
    frame_dialog(dialog, multiline);
    accepted = dialog.exec() == QDialog::Accepted;
    return dialog.textValue();
}

bool confirm_action(QWidget* parent, QString const& title, QString const& text, QString const& action, QString const& cancel)
{
    QMessageBox dialog(QMessageBox::NoIcon, title, text, QMessageBox::Yes | QMessageBox::No, parent);
    dialog.setObjectName(QStringLiteral("confirmationDialog"));
    dialog.setTextFormat(Qt::PlainText);
    dialog.button(QMessageBox::Yes)->setText(action);
    dialog.button(QMessageBox::Yes)->setObjectName(QStringLiteral("confirmationActionButton"));
    dialog.button(QMessageBox::No)->setText(cancel);
    dialog.button(QMessageBox::No)->setObjectName(QStringLiteral("confirmationCancelButton"));
    for (auto* button : dialog.buttons())
    {
        button->setIcon({});
        button->style()->unpolish(button);
        button->style()->polish(button);
    }
    dialog.setDefaultButton(QMessageBox::No);
    dialog.setEscapeButton(QMessageBox::No);
    auto const& sizes = chat_theme::metrics().dialog;
    dialog.layout()->setContentsMargins(sizes.padding, sizes.padding, sizes.padding, sizes.padding);
    dialog.layout()->setSpacing(sizes.spacing);
    frame_dialog(dialog, false);
    return dialog.exec() == QMessageBox::Yes;
}

QString chat_style_sheet() { return theme_manager::instance().style_sheet(); }

QFont chat_font(QFont base, int pixel_size, bool semibold)
{
    base.setPixelSize(pixel_size);
    auto const& weight = chat_theme::metrics().weight;
    base.setWeight(static_cast<QFont::Weight>(semibold ? weight.semibold : weight.regular));
    return base;
}
