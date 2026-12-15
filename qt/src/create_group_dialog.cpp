#include "empty_state.hpp"
#include "create_group_dialog.hpp"
#include "avatar.hpp"
#include "icons.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "user_delegate.hpp"
#include "user_model.hpp"
#include <chat/text.hpp>
#include <QDialogButtonBox>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QPushButton>
#include <QSet>
#include <QSignalBlocker>
#include <QHBoxLayout>
#include <QScreen>
#include <QShortcut>
#include <QVBoxLayout>
#include <algorithm>

namespace
{
constexpr int kBadgeSize = 48;

void toggle_member(QListWidgetItem& item)
{
    bool const checked = !item.data(user_delegate::kChosenRole).toBool();
    item.setData(Qt::AccessibleDescriptionRole, checked ? QStringLiteral("已选中") : QStringLiteral("未选中"));
    item.setData(user_delegate::kChosenRole, checked);
}
}

create_group_dialog::create_group_dialog(QWidget* parent, bool invite) : QDialog(parent)
{
    setObjectName(invite ? QStringLiteral("groupInviteDialog") : QStringLiteral("createGroupDialog"));
    setWindowTitle(invite ? QStringLiteral("邀请好友") : QStringLiteral("创建群聊"));
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    layout->setContentsMargins(0, 0, 0, chat_theme::kDialogPadding);
    layout->setSpacing(0);
    auto* top = new QVBoxLayout;
    top->setContentsMargins(chat_theme::kDialogPadding, 4, chat_theme::kDialogPadding, 4);
    top->setSpacing(chat_theme::kDialogSpacing);
    title_ = invite ? nullptr : new QLineEdit(this);
    if (title_)
    {
        auto* identity = new QHBoxLayout;
        identity->setSpacing(14);
        badge_ = new QLabel(this);
        badge_->setObjectName(QStringLiteral("newGroupBadge"));
        badge_->setFixedSize(kBadgeSize, kBadgeSize);
        badge_->setAlignment(Qt::AlignCenter);
        identity->addWidget(badge_);
        title_->setObjectName(QStringLiteral("newGroupTitleEdit"));
        title_->setPlaceholderText(QStringLiteral("群名称"));
        title_->setAccessibleName(title_->placeholderText());
        identity->addWidget(title_, 1);
        top->addLayout(identity);
        top->addSpacing(4);
        connect(&theme_manager::instance(), &theme_manager::changed, this, &create_group_dialog::refresh_badge);
        refresh_badge();
    }
    search_ = new QLineEdit(this);
    search_->setObjectName(QStringLiteral("groupContactSearch"));
    style_search_field(*search_);
    search_->setPlaceholderText(QStringLiteral("搜索好友"));
    top->addWidget(search_);
    layout->addLayout(top);

    auto* section = new QHBoxLayout;
    section->setContentsMargins(chat_theme::kDialogPadding, 12, chat_theme::kDialogPadding, 6);
    auto* heading = new QLabel(invite ? QStringLiteral("选择要邀请的好友") : QStringLiteral("选择成员"), this);
    heading->setObjectName(QStringLiteral("requestHeading"));
    section->addWidget(heading, 1);
    selected_count_ = new QLabel(this);
    selected_count_->setObjectName(QStringLiteral("groupSelectedCount"));
    section->addWidget(selected_count_);
    layout->addLayout(section);

    list_ = new QListWidget(this);
    list_->setObjectName(QStringLiteral("groupContactPicker"));
    list_->setAccessibleName(QStringLiteral("选择群成员"));
    list_->setItemDelegate(new user_delegate(list_, {}, user_delegate::layout::kPicker));
    list_->setFrameShape(QFrame::NoFrame);
    list_->setMouseTracking(true);
    list_->setUniformItemSizes(true);
    list_->setMinimumHeight(110);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    layout->addWidget(list_, 1);
    empty_ = new empty_state(*list_->viewport(), QStringLiteral("groupPickerEmpty"));
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, this);
    buttons->setContentsMargins(chat_theme::kDialogPadding, 16, chat_theme::kDialogPadding, 0);
    proceed_ = buttons->button(QDialogButtonBox::Ok);
    proceed_->setObjectName(invite ? QStringLiteral("groupInviteSubmitButton") : QStringLiteral("groupCreateButton"));
    proceed_->setProperty("primary", true);
    proceed_->setText(invite ? QStringLiteral("邀请") : QStringLiteral("创建群聊"));
    buttons->button(QDialogButtonBox::Cancel)->setText(QStringLiteral("取消"));
    layout->addWidget(buttons);
    connect(buttons, &QDialogButtonBox::accepted, this, &QDialog::accept);
    connect(buttons, &QDialogButtonBox::rejected, this, &QDialog::reject);
    if (title_)
    {
        connect(title_, &QLineEdit::textChanged, this, &create_group_dialog::update_proceed);
    }
    connect(list_, &QListWidget::itemClicked, this, [](QListWidgetItem* item) { toggle_member(*item); });
    auto* choose_by_keyboard = new QShortcut(QKeySequence(Qt::Key_Space), list_);
    choose_by_keyboard->setContext(Qt::WidgetShortcut);
    connect(choose_by_keyboard,
            &QShortcut::activated,
            list_,
            [this]
            {
                if (auto* item = list_->currentItem(); item && !item->isHidden())
                {
                    toggle_member(*item);
                }
            });
    connect(list_->model(),
            &QAbstractItemModel::dataChanged,
            this,
            [this](QModelIndex const&, QModelIndex const&, QList<int> const& roles)
            {
                if (roles.contains(user_delegate::kChosenRole))
                {
                    update_selection();
                }
            });
    connect(search_, &QLineEdit::textChanged, this, &create_group_dialog::filter_contacts);
    update_selection();
    (title_ ? title_ : search_)->setFocus(Qt::OtherFocusReason);
}

void create_group_dialog::refresh_badge() { badge_->setPixmap(svg_icon(u"groups", themed("accent"), {24, 24}).pixmap(24, 24)); }

void create_group_dialog::filter_contacts()
{
    auto const query = search_->text().trimmed();
    bool found = false;
    for (int row = 0; row < list_->count(); ++row)
    {
        auto* item = list_->item(row);
        const bool match = item->data(user_model::kSearchRole).toString().contains(query, Qt::CaseInsensitive);
        item->setHidden(!match);
        found |= match;
    }
    empty_->set_message(found             ? QString{}
                        : query.isEmpty() ? QStringLiteral("暂无可选好友")
                                          : QStringLiteral("未找到好友"),
                        query.isEmpty() ? u"contacts" : u"search");
}

void create_group_dialog::update_selection()
{
    auto const count = selected_members().size();
    selected_count_->setText(count ? QStringLiteral("已选 %1 人").arg(count) : QString{});
    update_proceed();
}

void create_group_dialog::update_proceed()
{
    proceed_->setEnabled(!selected_members().isEmpty() && (!title_ || chat::valid_group_title(title_->text().toUtf8().toStdString())));
}

void create_group_dialog::set_contacts(user_model const& contacts, qint64 self, avatar_cache const& avatars)
{
    QList<user_data> candidates;
    for (int row = 0; row < contacts.rowCount(); ++row)
    {
        if (auto const* user = contacts.user_at(contacts.index(row, 0)); user && user->id != self)
        {
            candidates.push_back(*user);
        }
    }
    set_candidates(candidates, &avatars);
}

void create_group_dialog::set_candidates(QList<user_data> const& candidates, avatar_cache const* avatars)
{
    const auto ids = selected_members();
    const QSet<qint64> chosen(ids.begin(), ids.end());
    {
        const QSignalBlocker blocked(list_);
        list_->clear();
        for (auto const& user : candidates)
        {
            auto* item = new QListWidgetItem(user.display_name(), list_);
            item->setData(Qt::UserRole, user.id);
            item->setData(Qt::DecorationRole, avatars ? avatars->image(user.id) : QPixmap{});
            item->setData(user_model::kOnlineRole, user.online);
            item->setData(user_model::kLastSeenRole, user.last_seen);
            item->setData(user_delegate::kChosenRole, chosen.contains(user.id));
            item->setData(Qt::AccessibleDescriptionRole, chosen.contains(user.id) ? QStringLiteral("已选中") : QStringLiteral("未选中"));
            const auto search = QStringList{user.username, user.nickname, user.remark}.join(u'\n');
            item->setData(user_model::kSearchRole, search);
            item->setToolTip(user.username);
        }
    }
    filter_contacts();
    update_selection();
    if (!sized_)
    {
        sized_ = true;
        layout()->activate();
        auto const viewport = std::clamp<int>(list_->count() * chat_theme::kMemberRowHeight + 4, list_->minimumHeight(), 380);
        auto const requested = layout()->minimumSize().height() - list_->minimumHeight() + viewport;
        resize(460, std::min(requested, screen()->availableGeometry().height() - 46));
    }
}

QString create_group_dialog::group_title() const { return title_->text(); }

QList<qint64> create_group_dialog::selected_members() const
{
    QList<qint64> members;
    for (int row = 0; row < list_->count(); ++row)
    {
        auto* item = list_->item(row);
        auto const id = item->data(Qt::UserRole).toLongLong();
        if (item->data(user_delegate::kChosenRole).toBool())
        {
            members.push_back(id);
        }
    }
    return members;
}
