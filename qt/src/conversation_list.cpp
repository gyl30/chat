#include "conversation_list.hpp"
#include <chat/text.hpp>

#include <algorithm>
#include <functional>
#include <limits>
#include <utility>

#include <QAbstractItemModel>
#include <QApplication>
#include <QDateTime>
#include <QDrag>
#include <QDragEnterEvent>
#include <QDragMoveEvent>
#include <QDropEvent>
#include <QLabel>
#include <QListView>
#include <QMenu>
#include <QPushButton>
#include <QMimeData>
#include <QMouseEvent>
#include <QScrollBar>
#include <QSettings>
#include <QTimer>
#include <QVBoxLayout>

#include "conversation_delegate.hpp"
#include "conversation_model.hpp"
#include "empty_state.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "smooth_scroll.hpp"

namespace
{
QIcon menu_icon(QStringView name, char const* color = "text_secondary") { return svg_icon(name, themed(color)); }

class conversation_list_view final : public QListView
{
   public:
    using QListView::QListView;
    std::function<void(qint64, qint64)> move_to_folder_;

   protected:
    void mousePressEvent(QMouseEvent* event) override
    {
        auto* rooms = static_cast<conversation_model*>(model());
        auto pos = event->position().toPoint();
        auto const* item = rooms->conversation_at(indexAt(pos));
        drag_conversation_ = event->button() == Qt::LeftButton && !rooms->folders().isEmpty() && item ? item->id : 0;
        drag_origin_ = pos;
        QListView::mousePressEvent(event);
    }
    void mouseMoveEvent(QMouseEvent* event) override
    {
        if (!drag_conversation_ || !(event->buttons() & Qt::LeftButton))
        {
            QListView::mouseMoveEvent(event);
            return;
        }
        if ((event->position().toPoint() - drag_origin_).manhattanLength() < QApplication::startDragDistance())
        {
            return;
        }
        QDrag drag(this);
        auto* mime = new QMimeData;
        mime->setData("application/x-chat-conversation", QByteArray::number(std::exchange(drag_conversation_, 0)));
        drag.setMimeData(mime);
        drag.exec(Qt::MoveAction);
    }
    void mouseReleaseEvent(QMouseEvent* event) override
    {
        drag_conversation_ = 0;
        QListView::mouseReleaseEvent(event);
    }
    void dragEnterEvent(QDragEnterEvent* e) override
    {
        if (e->source() == this)
        {
            e->acceptProposedAction();
        }
    }
    void dragMoveEvent(QDragMoveEvent* e) override
    {
        if (e->source() == this && indexAt(e->position().toPoint()).isValid())
        {
            e->acceptProposedAction();
        }
    }
    void dropEvent(QDropEvent* e) override
    {
        auto target = indexAt(e->position().toPoint());
        if (e->source() != this || !target.isValid())
        {
            return;
        }
        move_to_folder_(e->mimeData()->data("application/x-chat-conversation").toLongLong(),
                        target.data(conversation_model::kFolderRole).toLongLong());
        e->acceptProposedAction();
    }

   private:
    qint64 drag_conversation_ = 0;
    QPoint drag_origin_;
};
}

conversation_list::conversation_list(conversation_model& model, QWidget* parent) : QWidget(parent), model_(model)
{
    setObjectName(QStringLiteral("sidebarRooms"));
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    status_ = new QLabel(this);
    status_->setObjectName(QStringLiteral("subtleText"));
    status_->setContentsMargins(chat_theme::metrics().sidebar.status_margins);
    status_->hide();
    layout->addWidget(status_);

    auto* list = new conversation_list_view(this);
    view_ = list;
    list->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list->verticalScrollBar()->setSingleStep(24);
    smooth_scroll::attach(*list);
    list->setDragDropMode(QAbstractItemView::DropOnly);
    list->move_to_folder_ = [this](qint64 id, qint64 folder)
    {
        if (connection_available_)
        {
            emit move_conversation_to_folder(id, folder);
        }
    };
    view_->setObjectName(QStringLiteral("conversationList"));
    view_->setAccessibleName(QStringLiteral("会话列表"));
    view_->setModel(&model_);
    empty_ = new empty_state(*view_->viewport(), QStringLiteral("conversationsEmpty"));
    add_friend_ = empty_->add_action(QStringLiteral("添加好友"), QStringLiteral("emptyAddFriendButton"));
    create_group_ = empty_->add_action(QStringLiteral("创建群聊"), QStringLiteral("emptyCreateGroupButton"));
    connect(add_friend_, &QPushButton::clicked, this, &conversation_list::add_friend_requested);
    connect(create_group_, &QPushButton::clicked, this, &conversation_list::create_group_requested);
    auto* delegate = new conversation_delegate(view_);
    delegate_ = delegate;
    view_->setItemDelegate(delegate);
    view_->setSelectionMode(QAbstractItemView::SingleSelection);
    view_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    view_->setVerticalScrollBarPolicy(Qt::ScrollBarAsNeeded);
    view_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    view_->setMouseTracking(true);
    view_->setContextMenuPolicy(Qt::CustomContextMenu);
    view_->verticalScrollBar()->setSingleStep(24);
    layout->addWidget(view_, 1);

    expiry_timer_ = new QTimer(this);
    expiry_timer_->setSingleShot(true);
    connect(expiry_timer_,
            &QTimer::timeout,
            this,
            [this]
            {
                view_->viewport()->update();
                emit notification_expired();
            });
    connect(delegate,
            &conversation_delegate::body_clicked,
            this,
            [this](QModelIndex const& index)
            {
                if (index.data(conversation_model::kFolderHeaderRole).toBool())
                {
                    toggle_folder(index.data(conversation_model::kFolderRole).toLongLong());
                }
                else
                {
                    choose(index);
                }
            });
    connect(delegate,
            &conversation_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            {
                if (auto const* item = model_.conversation_at(index))
                {
                    emit avatar_clicked(*item);
                }
            });
    connect(view_, &QListView::activated, this, &conversation_list::choose);
    connect(view_, &QWidget::customContextMenuRequested, this, &conversation_list::show_menu);
    connect(&model_, &QAbstractItemModel::modelReset, this, &conversation_list::refresh_filter);
    connect(&model_,
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const&, QModelIndex const&, QList<int> const& roles)
            {
                if (roles.isEmpty() || roles.contains(Qt::DisplayRole) || roles.contains(conversation_model::kUsernameRole) ||
                    roles.contains(conversation_model::kLastTextRole))
                {
                    refresh_filter();
                }
            });
}

void conversation_list::set_connection_available(bool available)
{
    connection_available_ = available;
    add_friend_->setEnabled(available);
    create_group_->setEnabled(available);
}

void conversation_list::choose(QModelIndex const& index)
{
    if (auto const* item = model_.conversation_at(index))
    {
        emit conversation_chosen(*item);
    }
}

void conversation_list::set_status(QString text)
{
    const bool empty = model_.items().empty() && !text.isEmpty();
    auto const settled = text == QStringLiteral("暂无会话");
    if (empty && text == QStringLiteral("正在加载…"))
    {
        empty_->set_loading(text);
    }
    else
    {
        empty_->set_message(empty ? text : QString{}, settled ? u"chat" : QStringView{}, {}, settled);
    }
    status_->setText(text);
    status_->setVisible(!text.isEmpty() && !empty);
}

void conversation_list::set_query(QString query)
{
    query_ = query.trimmed();
    refresh_filter();
}

void conversation_list::select(qint64 conversation)
{
    auto const index = model_.index_for_conversation(conversation);
    if (index.isValid())
    {
        view_->setCurrentIndex(index);
    }
    else
    {
        clear_selection();
    }
}

void conversation_list::choose_adjacent(qint64 conversation, int step)
{
    auto const current = model_.index_for_conversation(conversation);
    for (int row = current.isValid() ? current.row() + step : (step > 0 ? 0 : model_.rowCount() - 1); row >= 0 && row < model_.rowCount();
         row += step)
    {
        auto const index = model_.index(row, 0);
        if (!view_->isRowHidden(row) && model_.conversation_at(index))
        {
            view_->setCurrentIndex(index);
            view_->scrollTo(index);
            choose(index);
            return;
        }
    }
}

void conversation_list::clear_selection()
{
    view_->setCurrentIndex({});
    view_->clearSelection();
}

void conversation_list::watch_mute_expiry()
{
    auto const now = QDateTime::currentMSecsSinceEpoch();
    qint64 nearest = 0;
    for (int row = 0; row < model_.rowCount(); ++row)
    {
        auto const* item = model_.conversation_at(model_.index(row, 0));
        if (item && !item->hidden && item->notifications == chat::notification_level::kMuted && item->mute_until > now &&
            (nearest == 0 || item->mute_until < nearest))
        {
            nearest = item->mute_until;
        }
    }
    if (nearest)
    {
        expiry_timer_->start(static_cast<int>(std::min<qint64>(nearest - now, std::numeric_limits<int>::max())));
    }
    else
    {
        expiry_timer_->stop();
    }
}

void conversation_list::restore_folders(QString const& settings_key)
{
    settings_key_ = settings_key;
    QSet<qint64> collapsed;
    for (auto const& id : QSettings().value(settings_key_).toStringList())
    {
        collapsed.insert(id.toLongLong());
    }
    model_.set_collapsed(std::move(collapsed));
    model_.set_folders({});
}

void conversation_list::toggle_folder(qint64 folder)
{
    auto collapsed = model_.collapsed();
    if (!collapsed.remove(folder))
    {
        collapsed.insert(folder);
    }
    QStringList ids;
    for (auto id : collapsed)
    {
        ids.append(QString::number(id));
    }
    model_.set_collapsed(std::move(collapsed));
    QSettings().setValue(settings_key_, ids);
    refresh_filter();
    view_->viewport()->update();
}

void conversation_list::edit_folder_name(qint64 folder, QString current)
{
    bool ok = false;
    auto name = prompt_text(this, QStringLiteral("会话分组"), QStringLiteral("分组名称（最多 32 个字符）"), current, ok).trimmed();
    if (!ok)
    {
        return;
    }
    if (!chat::valid_group_name(name.toStdString(), chat::kUngroupedFolder))
    {
        emit notice(QStringLiteral("请输入 1–%1 个字符的分组名称，「%2」为系统保留名称。")
                        .arg(chat::kMaxLabelLength)
                        .arg(QString::fromUtf8(chat::kUngroupedFolder.data(), static_cast<qsizetype>(chat::kUngroupedFolder.size()))));
        return;
    }
    if (folder)
    {
        emit rename_conversation_folder(folder, name);
    }
    else
    {
        emit create_conversation_folder(name);
    }
}

void conversation_list::refresh_filter()
{
    int shown = 0;
    int section = -1;
    for (int row = 0; row < model_.rowCount(); ++row)
    {
        auto const index = model_.index(row, 0);
        if (index.data(conversation_model::kFolderHeaderRole).toBool())
        {
            view_->setRowHidden(row, !query_.isEmpty());
            continue;
        }
        auto const matched = (query_.isEmpty() && (model_.folders().isEmpty() ||
                                                   !model_.collapsed().contains(index.data(conversation_model::kFolderRole).toLongLong()))) ||
                             (!query_.isEmpty() && (index.data(Qt::DisplayRole).toString().contains(query_, Qt::CaseInsensitive) ||
                                                    index.data(conversation_model::kUsernameRole).toString().contains(query_, Qt::CaseInsensitive) ||
                                                    index.data(conversation_model::kLastTextRole).toString().contains(query_, Qt::CaseInsensitive)));
        auto const visible = matched && !model_.conversation_at(index)->hidden;
        view_->setRowHidden(row, !visible);
        shown += visible;
        if (visible && section < 0 && query_.isEmpty() && !model_.folders().isEmpty() &&
            index.data(conversation_model::kFolderRole).toLongLong() == 0)
        {
            section = row;
        }
    }
    if (delegate_->set_section_row(section))
    {
        view_->doItemsLayout();
    }
    if (model_.rowCount() > 0)
    {
        set_status(!query_.isEmpty() && shown == 0 ? QStringLiteral("没有匹配的聊天") : QString{});
    }
}

void conversation_list::add_list_actions(QMenu& menu)
{
    menu.addAction(QStringLiteral("新建会话分组"), this, [this] { edit_folder_name(0); })->setEnabled(connection_available_);
    menu.addAction(QStringLiteral("所有会话标为已读"), this, [this] { emit mark_read_scope(0, -1); })->setEnabled(connection_available_);
    emit local_content_requested(menu);
}

void conversation_list::show_menu(QPoint point)
{
    auto const index = view_->indexAt(point);
    if (connection_available_ && index.data(conversation_model::kFolderHeaderRole).toBool())
    {
        show_folder_menu(point, index);
        return;
    }
    auto const* item = model_.conversation_at(index);
    if (item && connection_available_)
    {
        show_room_menu(point, *item);
        return;
    }
    QMenu menu(this);
    emit menu_created(menu);
    add_list_actions(menu);
    menu.exec(view_->viewport()->mapToGlobal(point));
}

void conversation_list::show_folder_menu(QPoint point, QModelIndex const& index)
{
    auto id = index.data(conversation_model::kFolderRole).toLongLong();
    auto name = index.data().toString();
    QMenu menu(this);
    emit menu_created(menu);
    menu.addAction(QStringLiteral("本分组标为已读"), this, [this, id] { emit mark_read_scope(0, id); });
    menu.addSeparator();
    add_list_actions(*menu.addMenu(QStringLiteral("会话列表")));
    menu.addAction(QStringLiteral("重命名"), this, [this, id, name] { edit_folder_name(id, name); });
    menu.addAction(QStringLiteral("上移"), this, [this, id] { emit reorder_conversation_folder(id, true); })
        ->setEnabled(model_.folders().front().first != id);
    menu.addAction(QStringLiteral("下移"), this, [this, id] { emit reorder_conversation_folder(id, false); })
        ->setEnabled(model_.folders().back().first != id);
    menu.addSeparator();
    menu.addAction(QStringLiteral("删除分组"),
                   this,
                   [this, id]
                   {
                       if (confirm_action(this, QStringLiteral("删除分组"), QStringLiteral("分组内的会话将移出分组。"), QStringLiteral("删除")))
                       {
                           emit delete_conversation_folder(id);
                       }
                   });
    menu.exec(view_->viewport()->mapToGlobal(point));
}

void conversation_list::show_room_menu(QPoint point, conversation_data const& room)
{
    auto const conversation = room.id;
    auto const listed = [this](qint64 id)
    {
        auto const* item = model_.conversation_at(model_.index_for_conversation(id));
        return item && !item->hidden ? item : nullptr;
    };

    QMenu menu(this);
    emit menu_created(menu);
    style_menu_icons(menu, chat_theme::metrics().icon.menu);
    auto* pin = menu.addAction(menu_icon(u"pin"),
                               QString{},
                               [this, conversation, listed]
                               {
                                   if (auto const* item = listed(conversation); connection_available_ && item)
                                   {
                                       emit pin_requested(conversation, !item->pinned);
                                   }
                               });
    if (!model_.folders().isEmpty())
    {
        auto* move = menu.addMenu(menu_icon(u"groups"), QStringLiteral("移动到分组"));
        auto add = [this, move, conversation, current = room.folder](qint64 id, QString const& name)
        { move->addAction(name, this, [this, conversation, id] { emit move_conversation_to_folder(conversation, id); })->setEnabled(id != current); };
        for (auto const& [id, name] : model_.folders())
        {
            add(id, name);
        }
        if (room.folder != 0)
        {
            menu.addAction(
                menu_icon(u"close"), QStringLiteral("移出分组"), this, [this, conversation] { emit move_conversation_to_folder(conversation, 0); });
        }
    }
    menu.addSeparator();
    add_list_actions(*menu.addMenu(menu_icon(u"list"), QStringLiteral("会话列表")));
    auto* levels = menu.addMenu(menu_icon(u"bell"), QStringLiteral("通知"));
    auto add_level = [this, levels, conversation](QString title, chat::notification_level level, qint64 duration = 0)
    {
        return levels->addAction(
            svg_icon(level == chat::notification_level::kMuted ? u"bell-off" : u"bell", themed("text_secondary")),
            title,
            this,
            [this, conversation, level, duration]
            { emit notification_level_requested(conversation, level, duration ? QDateTime::currentMSecsSinceEpoch() + duration : 0); });
    };
    auto* all = add_level(QStringLiteral("全部通知"), chat::notification_level::kAll);
    auto* mentions = room.group() ? add_level(QStringLiteral("仅提及"), chat::notification_level::kMentions) : nullptr;
    add_level(QStringLiteral("免打扰 1 小时"), chat::notification_level::kMuted, 3600000);
    add_level(QStringLiteral("免打扰 8 小时"), chat::notification_level::kMuted, 28800000);
    auto* permanent = add_level(QStringLiteral("永久免打扰"), chat::notification_level::kMuted);
    auto* until = levels->addAction(QString{});
    until->setEnabled(false);
    for (auto* action : {all, permanent, until})
    {
        action->setCheckable(true);
    }
    if (mentions)
    {
        mentions->setCheckable(true);
    }
    menu.addSeparator();
    auto* mark_read =
        menu.addAction(menu_icon(u"check"), QStringLiteral("标为已读"), this, [this, conversation] { emit mark_read_scope(conversation, -1); });
    auto* mark_unread = menu.addAction(menu_icon(u"unread"),
                                       QString{},
                                       [this, conversation, listed]
                                       {
                                           if (auto const* item = listed(conversation); connection_available_ && item)
                                           {
                                               emit unread_mark_requested(conversation, !item->marked_unread);
                                           }
                                       });
    auto refresh = [this, conversation, pin, mark_read, mark_unread, all, mentions, permanent, until, &menu]
    {
        auto const* current = model_.conversation_at(model_.index_for_conversation(conversation));
        if (!current || current->hidden || !connection_available_)
        {
            menu.close();
            return;
        }
        pin->setText(current->pinned ? QStringLiteral("取消置顶") : QStringLiteral("置顶"));
        mark_read->setVisible(current->unread > 0);
        mark_unread->setText(current->marked_unread ? QStringLiteral("清除未读标记") : QStringLiteral("标记未读"));
        auto const muted = current->muted();
        auto const mentions_only = mentions && current->notifications == chat::notification_level::kMentions;
        all->setChecked(!muted && !mentions_only);
        permanent->setChecked(muted && !current->mute_until);
        auto const check = svg_icon(u"check", themed("text_secondary"));
        auto const bell = svg_icon(u"bell", themed("text_secondary"));
        all->setIcon(all->isChecked() ? check : bell);
        if (mentions)
        {
            mentions->setChecked(mentions_only);
            mentions->setIcon(mentions_only ? check : bell);
        }
        permanent->setIcon(permanent->isChecked() ? check : svg_icon(u"bell-off", themed("text_secondary")));
        until->setVisible(muted && current->mute_until > 0);
        if (until->isVisible())
        {
            until->setChecked(true);
            until->setIcon(check);
            until->setText(QStringLiteral("免打扰至 %1").arg(QDateTime::fromMSecsSinceEpoch(current->mute_until).toString("MM-dd HH:mm")));
        }
    };
    refresh();
    connect(levels, &QMenu::aboutToShow, &menu, refresh);
    connect(expiry_timer_, &QTimer::timeout, &menu, refresh);
    connect(&model_, &QAbstractItemModel::modelReset, &menu, refresh);
    connect(&model_, &QAbstractItemModel::dataChanged, &menu, refresh);
    menu.addSeparator();
    menu.addAction(menu_icon(u"hide"), QStringLiteral("隐藏会话"), [this, conversation] { emit history_view_requested(conversation, true); });
    menu.addAction(
        menu_icon(u"trash", "danger"), QStringLiteral("清空聊天记录"), [this, conversation] { emit history_view_requested(conversation, false); });
    menu.exec(view_->viewport()->mapToGlobal(point));
}
