#include "groups_panel.hpp"

#include <algorithm>

#include <QDialog>
#include <QHBoxLayout>
#include <QLineEdit>
#include <QListWidget>
#include <QMenu>
#include <QPushButton>
#include <QToolButton>
#include <QVBoxLayout>

#include "avatar.hpp"
#include "conversation_model.hpp"
#include "empty_state.hpp"
#include "theme.hpp"

groups_panel::groups_panel(QWidget& host, avatar_cache& avatars, conversation_model const& rooms)
    : QObject(&host), host_(host), avatars_(avatars), rooms_(rooms)
{
    dialog_ = new QDialog(&host_);
    dialog_->setObjectName(QStringLiteral("groupsDialog"));
    dialog_->setWindowTitle(QStringLiteral("群聊"));
    dialog_->setAccessibleName(QStringLiteral("群聊"));
    dialog_->setWindowFlags(Qt::Dialog | Qt::FramelessWindowHint);
    dialog_->setWindowModality(Qt::WindowModal);
    dialog_->resize(460, 560);
    dialog_->setMinimumSize(390, 460);
    auto* layout = new QVBoxLayout(dialog_);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);
    frame_dialog(*dialog_, false);

    search_ = new QLineEdit(dialog_);
    search_->setObjectName(QStringLiteral("groupSearchEdit"));
    search_->setPlaceholderText(QStringLiteral("搜索群聊"));
    search_->setAccessibleName(QStringLiteral("搜索群聊"));
    style_search_field(*search_);
    auto* search_row = new QHBoxLayout;
    search_row->setContentsMargins(16, 2, 16, 4);
    search_row->addWidget(search_, 1);
    layout->addLayout(search_row);

    applications_button_ = new QToolButton(dialog_);
    applications_button_->setObjectName(QStringLiteral("groupApplicationsButton"));
    applications_button_->setProperty("navigationTool", true);
    applications_button_->setText(QStringLiteral("待处理入群申请"));
    applications_button_->setPopupMode(QToolButton::InstantPopup);
    applications_ = new QMenu(applications_button_);
    applications_button_->setMenu(applications_);
    layout->addWidget(applications_button_);

    list_ = new QListWidget(dialog_);
    list_->setObjectName(QStringLiteral("joinedGroupsList"));
    list_->setAccessibleName(QStringLiteral("群聊列表"));
    list_->setContextMenuPolicy(Qt::CustomContextMenu);
    list_->setIconSize(QSize(34, 34));
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("groupsEmpty"));

    create_button_ = new QPushButton(QStringLiteral("创建群聊"), dialog_);
    join_button_ = new QPushButton(QStringLiteral("加入群聊"), dialog_);
    auto* footer = new QHBoxLayout;
    footer->setContentsMargins(16, 6, 16, 10);
    for (auto* button : {create_button_, join_button_})
    {
        button->setAutoDefault(false);
        button->setFixedHeight(36);
        footer->addWidget(button);
    }
    footer->addStretch();
    layout->addLayout(footer);

    connect(applications_, &QMenu::aboutToShow, this, &groups_panel::fill_applications);
    connect(search_, &QLineEdit::textChanged, this, &groups_panel::refresh);
    connect(&rooms_, &QAbstractItemModel::modelReset, this, &groups_panel::refresh);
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
    connect(list_, &QListWidget::itemClicked, this, &groups_panel::open);
    connect(list_, &QListWidget::itemActivated, this, &groups_panel::open);
    connect(list_, &QWidget::customContextMenuRequested, this, &groups_panel::row_menu);
    connect(create_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                dialog_->accept();
                emit create_requested();
            });
    connect(join_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                dialog_->accept();
                emit join_requested();
            });
    refresh();
}

void groups_panel::show()
{
    if (dialog_->isVisible())
    {
        dialog_->raise();
        dialog_->activateWindow();
        return;
    }
    search_->clear();
    refresh();
    dialog_->open();
    search_->setFocus();
}

void groups_panel::close() { dialog_->reject(); }

void groups_panel::set_connection_available(bool available)
{
    create_button_->setEnabled(available);
    join_button_->setEnabled(available);
}

void groups_panel::refresh()
{
    list_->clear();
    applications_button_->setVisible(std::ranges::any_of(rooms_.items(), [](auto const& room) { return room.join_requests > 0; }));
    auto const query = search_->text().trimmed();
    for (bool owned : {true, false})
    {
        QListWidgetItem* heading = nullptr;
        for (auto const& room : rooms_.items())
        {
            if (!room.group || (room.speech_role == chat::member_role::kOwner) != owned || !room.username.contains(query, Qt::CaseInsensitive))
            {
                continue;
            }
            if (!heading)
            {
                heading = new QListWidgetItem(owned ? QStringLiteral("我创建的群聊") : QStringLiteral("我加入的群聊"), list_);
                heading->setFlags(Qt::NoItemFlags);
            }
            QString label = room.username + QStringLiteral("  ·  %1 人").arg(room.member_count);
            if (room.speech_role == chat::member_role::kAdmin)
            {
                label += QStringLiteral(" · 管理员");
            }
            if (room.join_requests)
            {
                label += QStringLiteral("  ·  %1 个入群申请").arg(room.join_requests);
            }
            auto* row = new QListWidgetItem(avatar_icon(room.username, 34, avatars_.image(room.avatar_key()), room.id), label, list_);
            row->setData(Qt::UserRole, room.id);
            row->setToolTip(label);
            row->setSizeHint(QSize(0, 46));
        }
    }
    empty_->set_message(list_->count()    ? QString{}
                        : query.isEmpty() ? QStringLiteral("暂无群聊")
                                          : QStringLiteral("未找到群聊"),
                        query.isEmpty() ? u"groups" : u"search");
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
                                         dialog_->accept();
                                         emit members_requested(id, current->username, true);
                                     }
                                 });
    }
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
    auto* info = menu.addAction(QStringLiteral("群资料"));
    if (menu.exec(list_->viewport()->mapToGlobal(point)) != info)
    {
        return;
    }
    if (auto room = find_room(id))
    {
        dialog_->accept();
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
