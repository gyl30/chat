#include "groups_panel.hpp"

#include <algorithm>

#include <QHBoxLayout>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPainter>
#include <QStyledItemDelegate>
#include <QPushButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "conversation_model.hpp"
#include "empty_state.hpp"
#include "icons.hpp"
#include "join_requests_view.hpp"
#include "list_dialog.hpp"
#include "list_search.hpp"
#include "natural_order.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "smooth_scroll.hpp"

namespace
{
constexpr int kDetailRole = Qt::UserRole + 1;

class group_row_delegate final : public QStyledItemDelegate
{
   public:
    using QStyledItemDelegate::QStyledItemDelegate;

    QSize sizeHint(QStyleOptionViewItem const&, QModelIndex const&) const override { return {0, chat_theme::metrics().list.group_row_height}; }

    void paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const override
    {
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        auto const rect = option.rect;
        auto font = option.font;
        if (option.state.testFlag(QStyle::State_Selected) || option.state.testFlag(QStyle::State_MouseOver))
        {
            painter->fillRect(rect, themed(option.state.testFlag(QStyle::State_Selected) ? "selected" : "canvas_hover"));
        }
        QRect const avatar{rect.left() + 16,
                           rect.center().y() - chat_theme::metrics().list.group_avatar / 2,
                           chat_theme::metrics().list.group_avatar,
                           chat_theme::metrics().list.group_avatar};
        painter->drawPixmap(
            avatar,
            index.data(Qt::DecorationRole).value<QIcon>().pixmap(chat_theme::metrics().list.group_avatar, chat_theme::metrics().list.group_avatar));
        auto const text = rect.adjusted(16 + chat_theme::metrics().list.group_avatar + 12, 0, -16, 0);
        font = chat_font(font, chat_theme::metrics().font.title, true);
        painter->setFont(font);
        painter->setPen(themed("text"));
        QFontMetrics const name_metrics(font);
        painter->drawText(QRect(text.left(), rect.center().y() - name_metrics.height() - 1, text.width(), name_metrics.height()),
                          Qt::AlignLeft | Qt::AlignVCenter,
                          name_metrics.elidedText(index.data().toString(), Qt::ElideRight, text.width()));
        auto const small = chat_font(option.font, chat_theme::metrics().font.meta);
        painter->setFont(small);
        painter->setPen(themed("text_secondary"));
        QFontMetrics const detail_metrics(small);
        painter->drawText(QRect(text.left(), rect.center().y() + 2, text.width(), detail_metrics.height()),
                          Qt::AlignLeft | Qt::AlignVCenter,
                          detail_metrics.elidedText(index.data(kDetailRole).toString(), Qt::ElideRight, text.width()));
        painter->restore();
    }
};

QString room_detail(conversation_data const& room)
{
    QStringList parts{QStringLiteral("%1 位成员").arg(room.member_count)};
    if (room.speech_role == chat::member_role::kOwner)
    {
        parts.push_back(QStringLiteral("群主"));
    }
    else if (room.speech_role == chat::member_role::kAdmin)
    {
        parts.push_back(QStringLiteral("管理员"));
    }
    if (room.group_muted)
    {
        parts.push_back(QStringLiteral("全员禁言"));
    }
    else if (room.speech_blocked())
    {
        parts.push_back(QStringLiteral("你已被禁言"));
    }
    if (room.join_requests > 0)
    {
        parts.push_back(QStringLiteral("%1 个入群申请").arg(room.join_requests));
    }
    return parts.join(QStringLiteral(" · "));
}
}

groups_panel::groups_panel(QWidget& host, avatar_cache& avatars, conversation_model const& rooms) : QObject(&host), avatars_(avatars), rooms_(rooms)
{
    dialog_ = new list_dialog(QStringLiteral("群聊"), QStringLiteral("groupsDialog"), host);
    page_ = new QWidget(dialog_);
    page_->setObjectName(QStringLiteral("groupsPage"));
    dialog_->set_content(*page_);
    auto* layout = new QVBoxLayout(page_);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    create_button_ = dialog_->add_button(QStringLiteral("创建群聊"), QStringLiteral("createGroupButton"));
    join_button_ = dialog_->add_button(QStringLiteral("加入群聊"), QStringLiteral("joinGroupButton"));
    connect(create_button_, &QPushButton::clicked, this, &groups_panel::create_requested);
    connect(join_button_, &QPushButton::clicked, this, &groups_panel::join_requested);

    search_ = new QLineEdit(page_);
    search_->setObjectName(QStringLiteral("groupSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索群聊"));
    search_->setAccessibleName(QStringLiteral("搜索群聊"));
    style_search_field(*search_);
    auto* search_row = new QHBoxLayout;
    search_row->setContentsMargins(chat_theme::metrics().sidebar.list_search_margins);
    search_row->addWidget(search_, 1);
    layout->addLayout(search_row);

    list_ = new QListWidget(page_);
    list_->setObjectName(QStringLiteral("joinedGroupsList"));
    list_->setAccessibleName(QStringLiteral("群聊列表"));
    list_->setContextMenuPolicy(Qt::CustomContextMenu);
    list_->setItemDelegate(new group_row_delegate(list_));
    list_->setMouseTracking(true);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    smooth_scroll::attach(*list_);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("groupsEmpty"));

    connect(search_, &QLineEdit::textChanged, this, &groups_panel::refresh);
    connect(&rooms_, &QAbstractItemModel::modelReset, this, &groups_panel::refresh);
    connect(&rooms_, &QAbstractItemModel::dataChanged, this, &groups_panel::refresh);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 key)
            {
                if (key < 0 && dialog_->isVisible())
                {
                    refresh();
                }
            });
    new list_search(
        *search_,
        *list_,
        [this] { return list_->count() ? list_->model()->index(0, 0) : QModelIndex{}; },
        [this](QModelIndex const& index) { open(list_->item(index.row())); });
    connect(list_, &QListWidget::itemClicked, this, &groups_panel::open);
    connect(list_, &QListWidget::itemActivated, this, &groups_panel::open);
    connect(list_, &QWidget::customContextMenuRequested, this, &groups_panel::row_menu);
    setup_requests_page(host);
    refresh_theme();
    refresh();
}

void groups_panel::setup_requests_page(QWidget& host)
{
    requests_dialog_ = new list_dialog(QStringLiteral("入群申请"), QStringLiteral("joinRequestsDialog"), host);
    auto* page = new QWidget(requests_dialog_);
    page->setObjectName(QStringLiteral("joinRequestsPage"));
    requests_dialog_->set_content(*page);
    auto* layout = new QVBoxLayout(page);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    requests_ = new join_requests_view(avatars_, true, page);
    layout->addWidget(requests_, 1);
    connect(requests_, &join_requests_view::response_requested, this, &groups_panel::join_response_requested);
    connect(requests_, &join_requests_view::more_requested, this, &groups_panel::join_requests_needed);
    connect(requests_, &join_requests_view::user_requested, this, &groups_panel::user_requested);
}

void groups_panel::show_requests()
{
    requested_counts_.clear();
    sync_request_groups();
    requests_dialog_->present();
    requests_->setFocus();
}

void groups_panel::sync_request_groups()
{
    QList<join_requests_view::group> groups;
    for (auto const& room : rooms_.items())
    {
        bool const manager = room.speech_role == chat::member_role::kOwner || room.speech_role == chat::member_role::kAdmin;
        if (!room.group() || !manager || (room.join_requests <= 0 && !requests_->has_group(room.id)))
        {
            continue;
        }
        groups.push_back({room.id, room.username});
        if (requested_counts_.value(room.id, -1) != room.join_requests)
        {
            requested_counts_.insert(room.id, room.join_requests);
            requests_->begin_loading(room.id);
            emit join_requests_needed(room.id, 0);
        }
    }
    std::ranges::stable_sort(groups, natural_less, [](auto const& entry) { return entry.title; });
    requests_->set_groups(groups);
}

void groups_panel::set_join_requests(qint64 conversation, QList<pending_request> const& requests, qint64 next, bool older, QString const& error)
{
    if (!error.isEmpty())
    {
        requests_->set_error(conversation, error);
        return;
    }
    requests_->set_requests(conversation, requests, next, older);
}

void groups_panel::finish_join_response(qint64 conversation, qint64 user, bool accept, QString const& error)
{
    if (!requests_->has_group(conversation))
    {
        return;
    }
    requests_->finish_response(conversation, user, accept, error.isEmpty());
    if (!error.isEmpty() && requests_dialog_->isVisible())
    {
        emit failed(error);
    }
}

void groups_panel::show()
{
    if (!dialog_->isVisible())
    {
        search_->clear();
        refresh();
    }
    dialog_->present();
    search_->setFocus();
}

void groups_panel::close()
{
    dialog_->reject();
    requests_dialog_->reject();
}

void groups_panel::set_connection_available(bool available)
{
    create_button_->setEnabled(available);
    join_button_->setEnabled(available);
    requests_->set_connection_available(available);
}

void groups_panel::refresh_theme() { list_->viewport()->update(); }

void groups_panel::refresh()
{
    auto const selected = list_->currentItem() ? list_->currentItem()->data(Qt::UserRole).toLongLong() : 0;
    list_->clear();
    if (requests_dialog_->isVisible())
    {
        sync_request_groups();
    }
    auto const query = search_->text().trimmed();
    auto rooms = rooms_.items();
    std::ranges::stable_sort(rooms, natural_less, &conversation_data::username);
    for (auto const& room : rooms)
    {
        if (!room.group() || !room.username.contains(query, Qt::CaseInsensitive))
        {
            continue;
        }
        auto const detail = room_detail(room);
        auto* row = new QListWidgetItem(
            avatar_icon(room.username, chat_theme::metrics().list.group_avatar, avatars_.image(room.avatar_key()), room.id), room.username, list_);
        row->setData(Qt::UserRole, room.id);
        row->setData(kDetailRole, detail);
        row->setData(Qt::AccessibleDescriptionRole, detail);
        if (room.id == selected)
        {
            list_->setCurrentItem(row);
        }
    }
    empty_->set_message(list_->count()    ? QString{}
                        : query.isEmpty() ? QStringLiteral("暂无群聊")
                                          : QStringLiteral("未找到群聊"),
                        query.isEmpty() ? u"groups" : u"search",
                        {},
                        query.isEmpty());
}

void groups_panel::open(QListWidgetItem* row)
{
    if (auto room = find_room(row->data(Qt::UserRole).toLongLong()))
    {
        dialog_->accept();
        emit conversation_requested(*room);
    }
}

void groups_panel::row_menu(QPoint point)
{
    auto* row = list_->itemAt(point);
    auto const id = row ? row->data(Qt::UserRole).toLongLong() : 0;
    if (!id)
    {
        return;
    }
    QMenu menu(list_);
    auto* chat = menu.addAction(QStringLiteral("发消息"));
    auto* info = menu.addAction(QStringLiteral("群资料"));
    auto* chosen = menu.exec(list_->viewport()->mapToGlobal(point));
    if (chosen == chat)
    {
        open(row);
        return;
    }
    if (chosen != info)
    {
        return;
    }
    if (auto room = find_room(id))
    {
        emit members_requested(id, room->username, false);
    }
}

std::optional<conversation_data> groups_panel::find_room(qint64 id) const
{
    if (auto const* item = rooms_.conversation_at(rooms_.index_for_conversation(id)))
    {
        return *item;
    }
    return std::nullopt;
}
