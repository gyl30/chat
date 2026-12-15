#include "groups_panel.hpp"

#include <algorithm>

#include <QHBoxLayout>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPainter>
#include <QPushButton>
#include <QShortcut>
#include <QStackedWidget>
#include <QStyledItemDelegate>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "conversation_model.hpp"
#include "empty_state.hpp"
#include "icons.hpp"
#include "sidebar_page_bar.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
constexpr int kDetailRole = Qt::UserRole + 1;
constexpr int kRowHeight = 60;
constexpr int kHeadingHeight = 34;
constexpr int kAvatarSize = 42;

class group_row_delegate final : public QStyledItemDelegate
{
   public:
    using QStyledItemDelegate::QStyledItemDelegate;

    QSize sizeHint(QStyleOptionViewItem const&, QModelIndex const& index) const override
    {
        return {0, index.flags() == Qt::NoItemFlags ? kHeadingHeight : kRowHeight};
    }

    void paint(QPainter* painter, QStyleOptionViewItem const& option, QModelIndex const& index) const override
    {
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        auto const rect = option.rect;
        auto font = option.font;
        if (index.flags() == Qt::NoItemFlags)
        {
            font.setWeight(QFont::DemiBold);
            painter->setFont(font);
            painter->setPen(themed("text_secondary"));
            painter->drawText(rect.adjusted(16, 10, -16, 0), Qt::AlignLeft | Qt::AlignVCenter, index.data().toString());
            painter->restore();
            return;
        }
        if (option.state.testFlag(QStyle::State_Selected) || option.state.testFlag(QStyle::State_MouseOver))
        {
            painter->fillRect(rect, themed(option.state.testFlag(QStyle::State_Selected) ? "selected" : "canvas_hover"));
        }
        QRect const avatar{rect.left() + 16, rect.center().y() - kAvatarSize / 2, kAvatarSize, kAvatarSize};
        painter->drawPixmap(avatar, index.data(Qt::DecorationRole).value<QIcon>().pixmap(kAvatarSize, kAvatarSize));
        auto const text = rect.adjusted(16 + kAvatarSize + 12, 0, -16, 0);
        font.setWeight(QFont::DemiBold);
        painter->setFont(font);
        painter->setPen(themed("text"));
        QFontMetrics const name_metrics(font);
        painter->drawText(QRect(text.left(), rect.center().y() - name_metrics.height() - 1, text.width(), name_metrics.height()),
                          Qt::AlignLeft | Qt::AlignVCenter,
                          name_metrics.elidedText(index.data().toString(), Qt::ElideRight, text.width()));
        auto small = option.font;
        small.setPointSizeF(small.pointSizeF() * 0.9);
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

groups_panel::groups_panel(QWidget& host, QStackedWidget& sidebar, avatar_cache& avatars, conversation_model const& rooms)
    : QObject(&host), sidebar_(sidebar), avatars_(avatars), rooms_(rooms)
{
    page_ = new QWidget(&sidebar_);
    page_->setObjectName(QStringLiteral("groupsPage"));
    page_->setAccessibleName(QStringLiteral("群聊"));
    sidebar_.addWidget(page_);
    auto* layout = new QVBoxLayout(page_);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    bar_ = new sidebar_page_bar(QStringLiteral("群聊"), page_);
    layout->addWidget(bar_);
    connect(bar_, &sidebar_page_bar::back_requested, this, &groups_panel::close);
    auto* leave = new QShortcut(QKeySequence(Qt::Key_Escape), page_);
    leave->setContext(Qt::WidgetWithChildrenShortcut);
    connect(leave, &QShortcut::activated, this, &groups_panel::close);

    search_ = new QLineEdit(page_);
    search_->setObjectName(QStringLiteral("groupSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索群聊"));
    search_->setAccessibleName(QStringLiteral("搜索群聊"));
    style_search_field(*search_);
    auto* search_row = new QHBoxLayout;
    search_row->setContentsMargins(16, 2, 16, 8);
    search_row->addWidget(search_, 1);
    layout->addLayout(search_row);

    create_button_ = make_entry(QStringLiteral("创建群聊"), QStringLiteral("createGroupEntry"));
    join_button_ = make_entry(QStringLiteral("加入群聊"), QStringLiteral("joinGroupEntry"));
    applications_button_ = make_entry(QStringLiteral("入群申请"), QStringLiteral("groupApplicationsButton"));
    applications_ = new QMenu(applications_button_);
    applications_button_->setMenu(applications_);
    for (auto* entry : {create_button_, join_button_, applications_button_})
    {
        layout->addWidget(entry);
    }

    list_ = new QListWidget(page_);
    list_->setObjectName(QStringLiteral("joinedGroupsList"));
    list_->setAccessibleName(QStringLiteral("群聊列表"));
    list_->setContextMenuPolicy(Qt::CustomContextMenu);
    list_->setItemDelegate(new group_row_delegate(list_));
    list_->setMouseTracking(true);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("groupsEmpty"));

    connect(applications_, &QMenu::aboutToShow, this, &groups_panel::fill_applications);
    connect(search_, &QLineEdit::textChanged, this, &groups_panel::refresh);
    connect(&rooms_, &QAbstractItemModel::modelReset, this, &groups_panel::refresh);
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this](qint64 key)
            {
                if (key < 0 && page_->isVisible())
                {
                    refresh();
                }
            });
    connect(list_, &QListWidget::itemClicked, this, &groups_panel::open);
    connect(list_, &QListWidget::itemActivated, this, &groups_panel::open);
    connect(list_, &QWidget::customContextMenuRequested, this, &groups_panel::row_menu);
    connect(create_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                close();
                emit create_requested();
            });
    connect(join_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                close();
                emit join_requested();
            });
    refresh_theme();
    refresh();
}

QPushButton* groups_panel::make_entry(QString const& text, QString const& name)
{
    auto* entry = new QPushButton(text, page_);
    entry->setObjectName(name);
    entry->setProperty("sidebarEntry", true);
    entry->setAccessibleName(text);
    entry->setAutoDefault(false);
    entry->setCursor(Qt::PointingHandCursor);
    entry->setFixedHeight(48);
    entry->setIconSize(chat_theme::kActionIcon);
    return entry;
}

void groups_panel::show()
{
    if (sidebar_.currentWidget() == page_)
    {
        return;
    }
    search_->clear();
    refresh();
    sidebar_.setCurrentWidget(page_);
    search_->setFocus();
}

void groups_panel::close()
{
    if (sidebar_.currentWidget() == page_)
    {
        sidebar_.setCurrentIndex(0);
    }
}

void groups_panel::set_connection_available(bool available)
{
    create_button_->setEnabled(available);
    join_button_->setEnabled(available);
}

void groups_panel::refresh_theme()
{
    bar_->refresh_theme();
    create_button_->setIcon(svg_icon(u"plus", themed("accent"), chat_theme::kActionIcon));
    join_button_->setIcon(svg_icon(u"link", themed("accent"), chat_theme::kActionIcon));
    applications_button_->setIcon(svg_icon(u"user-plus", themed("accent"), chat_theme::kActionIcon));
    list_->viewport()->update();
}

void groups_panel::refresh()
{
    list_->clear();
    qint64 requests = 0;
    for (auto const& room : rooms_.items())
    {
        requests += room.join_requests;
    }
    applications_button_->setVisible(requests > 0);
    applications_button_->setText(QStringLiteral("入群申请 · %1").arg(requests));
    auto const query = search_->text().trimmed();
    for (bool manage : {true, false})
    {
        QListWidgetItem* heading = nullptr;
        for (auto const& room : rooms_.items())
        {
            bool const manager = room.speech_role == chat::member_role::kOwner || room.speech_role == chat::member_role::kAdmin;
            if (!room.group || manager != manage || !room.username.contains(query, Qt::CaseInsensitive))
            {
                continue;
            }
            if (!heading)
            {
                heading = new QListWidgetItem(manage ? QStringLiteral("我管理的群聊") : QStringLiteral("我加入的群聊"), list_);
                heading->setFlags(Qt::NoItemFlags);
            }
            auto const detail = room_detail(room);
            auto* row =
                new QListWidgetItem(avatar_icon(room.username, kAvatarSize, avatars_.image(room.avatar_key()), room.id), room.username, list_);
            row->setData(Qt::UserRole, room.id);
            row->setData(kDetailRole, detail);
            row->setData(Qt::AccessibleDescriptionRole, detail);
            row->setToolTip(room.username + QStringLiteral("\n") + detail);
        }
    }
    empty_->set_message(list_->count()    ? QString{}
                        : query.isEmpty() ? QStringLiteral("暂无群聊")
                                          : QStringLiteral("未找到群聊"),
                        query.isEmpty() ? u"groups" : u"search",
                        list_->count() || !query.isEmpty() ? QString{} : QStringLiteral("创建一个群聊，或用邀请码加入"));
}

void groups_panel::fill_applications()
{
    applications_->clear();
    for (auto const& room : rooms_.items())
    {
        if (room.join_requests <= 0)
        {
            continue;
        }
        applications_->addAction(QStringLiteral("%1 (%2)").arg(room.username).arg(room.join_requests),
                                 this,
                                 [this, id = room.id]
                                 {
                                     if (auto current = find_room(id); current && current->join_requests > 0)
                                     {
                                         close();
                                         emit members_requested(id, current->username, true);
                                     }
                                 });
    }
}

void groups_panel::open(QListWidgetItem* row)
{
    if (auto room = find_room(row->data(Qt::UserRole).toLongLong()))
    {
        close();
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
    auto* info = menu.addAction(QStringLiteral("群资料"));
    if (menu.exec(list_->viewport()->mapToGlobal(point)) != info)
    {
        return;
    }
    if (auto room = find_room(id))
    {
        close();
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
