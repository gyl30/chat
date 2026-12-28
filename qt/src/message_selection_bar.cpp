#include "message_selection_bar.hpp"

#include <algorithm>

#include <QApplication>
#include <QClipboard>
#include <QHBoxLayout>
#include <QKeyEvent>
#include <QLabel>
#include <QMenu>
#include <QToolButton>

#include "icons.hpp"
#include "message_delegate.hpp"
#include "message_list_view.hpp"
#include "message_model.hpp"
#include "reading_navigator.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "tool_tips.hpp"

message_selection_bar::message_selection_bar(message_list_view& view, message_model& messages, reading_navigator& reading, QWidget* parent)
    : QWidget(parent), view_(view), messages_(messages), reading_(reading)
{
    setObjectName(QStringLiteral("messageSelectionBar"));
    auto* layout = new QHBoxLayout(this);
    layout->setContentsMargins(chat_theme::metrics().message.side_margin, 8, 16, 8);
    auto* cancel = add_button(QStringLiteral("cancelSelection"), QStringLiteral("取消选择"), QStringLiteral("back"));
    cancel->setToolTip(shortcut_tool_tip(cancel->accessibleName(), Qt::Key_Escape));
    count_ = new QLabel(this);
    count_->setObjectName(QStringLiteral("selectedMessageCount"));
    layout->addWidget(count_, 1);
    copy_ = add_button(QStringLiteral("copySelection"), QStringLiteral("复制所选消息"), QStringLiteral("copy"));
    copy_->setToolTip(shortcut_tool_tip(copy_->accessibleName(), QKeySequence::Copy));
    forward_ = add_button(QStringLiteral("forwardSelection"), QStringLiteral("转发所选消息"), QStringLiteral("send"));
    retract_ = add_button(QStringLiteral("retractSelection"), QStringLiteral("撤回所选消息"), QStringLiteral("trash"), true);

    connect(cancel, &QToolButton::clicked, this, [this] { set_selecting(false); });
    connect(copy_, &QToolButton::clicked, this, &message_selection_bar::copy_selected);
    connect(forward_, &QToolButton::clicked, this, [this] { emit forward_requested(selected_rows()); });
    connect(retract_, &QToolButton::clicked, this, [this] { emit retract_requested(selected_rows()); });

    view_.selection_finished_ = [this] { update(); };
    view_.installEventFilter(this);
    connect(view_.selectionModel(), &QItemSelectionModel::selectionChanged, this, &message_selection_bar::update);
    connect(&messages_, &QAbstractItemModel::modelReset, this, &message_selection_bar::update);
    connect(&messages_,
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const&, QModelIndex const&, QList<int> const& roles)
            {
                if (selecting() && roles.isEmpty())
                {
                    update();
                }
            });
    update();
}

QToolButton* message_selection_bar::add_button(QString const& name, QString const& text, QString const& icon, bool danger)
{
    auto* button = new QToolButton(this);
    button->setObjectName(name);
    button->setText(text);
    button->setAccessibleName(text);
    button->setToolTip(text);
    button->setProperty("navigationTool", true);
    button->setFixedSize(chat_theme::metrics().chat.selection_button, chat_theme::metrics().chat.selection_button);
    button->setIconSize(chat_theme::metrics().icon.action_size());
    auto refresh = [button, icon, danger] { button->setIcon(svg_icon(icon, themed(danger ? "danger" : "text"))); };
    refresh();
    connect(&theme_manager::instance(), &theme_manager::changed, button, refresh);
    button->installEventFilter(this);
    layout()->addWidget(button);
    return button;
}

bool message_selection_bar::selecting() const { return view_.selectionMode() == QAbstractItemView::ExtendedSelection; }

void message_selection_bar::set_selecting(bool enabled)
{
    reading_.preserve(
        [&]
        {
            static_cast<message_delegate*>(view_.itemDelegate())->clear_text_selection();
            view_.setSelectionMode(enabled ? QAbstractItemView::ExtendedSelection : QAbstractItemView::NoSelection);
            if (!enabled)
            {
                view_.clearSelection();
            }
            emit selecting_changed(enabled);
        });
    view_.viewport()->update();
}

void message_selection_bar::set_connection_available(bool available)
{
    connection_available_ = available;
    update();
}

QModelIndexList message_selection_bar::selected() const
{
    auto rows = view_.selectionModel()->selectedIndexes();
    std::ranges::sort(rows, {}, &QModelIndex::row);
    return rows;
}

QList<QPersistentModelIndex> message_selection_bar::selected_rows() const
{
    QList<QPersistentModelIndex> rows;
    for (auto const& ix : selected())
    {
        rows.emplaceBack(ix);
    }
    return rows;
}

void message_selection_bar::add_actions(QMenu& menu) const
{
    for (auto* button : {copy_, forward_, retract_})
    {
        if (button->isVisible())
        {
            auto* action = menu.addAction(button->icon(), button->text());
            action->setEnabled(button->isEnabled());
            connect(action, &QAction::triggered, button, &QToolButton::click);
        }
    }
}

void message_selection_bar::update()
{
    auto const rows = selected();
    count_->setText(QStringLiteral("已选 %1 条").arg(rows.size()));
    copy_->setEnabled(!rows.isEmpty());
    forward_->setEnabled(
        !rows.isEmpty() && connection_available_ &&
        std::ranges::all_of(rows, [](auto const& ix) { return ix.data(message_model::kContentRole).toString() == QStringLiteral("message"); }));
    bool const own = !rows.isEmpty() && std::ranges::all_of(rows, [](auto const& ix) { return ix.data(message_model::kOutgoingRole).toBool(); });
    retract_->setVisible(own);
    retract_->setEnabled(connection_available_ && own);
    if (rows.isEmpty() && selecting() && !view_.selecting_range())
    {
        set_selecting(false);
    }
}

void message_selection_bar::copy_selected()
{
    QStringList lines;
    for (auto const& ix : selected())
    {
        lines.append(ix.data(message_model::kTextRole).toString());
    }
    if (!lines.isEmpty())
    {
        QApplication::clipboard()->setText(lines.join(u'\n'));
    }
}

bool message_selection_bar::eventFilter(QObject* object, QEvent* event)
{
    if (event->type() == QEvent::KeyPress && selecting())
    {
        auto const* key = static_cast<QKeyEvent*>(event);
        if (key->key() == Qt::Key_Escape)
        {
            set_selecting(false);
            return true;
        }
        if (key->matches(QKeySequence::Copy))
        {
            copy_selected();
            return true;
        }
    }
    return QWidget::eventFilter(object, event);
}
