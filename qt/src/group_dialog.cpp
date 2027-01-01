#include "profile_controls.hpp"
#include "natural_order.hpp"
#include "profile_media.hpp"
#include "empty_state.hpp"
#include "group_dialog.hpp"
#include "group_governance_view.hpp"
#include "client_bridge.hpp"
#include "join_requests_view.hpp"
#include "toast.hpp"
#include "pinned_message_button.hpp"
#include "emoji_segments.hpp"
#include "create_group_dialog.hpp"
#include "chat_widget.hpp"
#include "presence.hpp"
#include "user_model.hpp"

#include <utility>

#include <chat/invite.hpp>
#include <chat/text.hpp>
#include "avatar.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "icons.hpp"
#include "user_delegate.hpp"
#include "smooth_scroll.hpp"

#include <QLabel>
#include <QLineEdit>
#include <QPlainTextEdit>
#include <QHBoxLayout>
#include <QMessageBox>
#include <QListWidget>
#include <QPushButton>
#include <QVBoxLayout>
#include <QClipboard>
#include <QGuiApplication>
#include <QCheckBox>
#include <QStackedWidget>
#include <QToolButton>
#include <QSignalBlocker>
#include <QMenu>
#include <QScrollArea>
#include <QKeyEvent>
#include <QScrollBar>
#include <QShortcut>
#include <QTimer>
#include <QInputDialog>

#include <algorithm>
#include <limits>

group_dialog::group_dialog(client_bridge& client,
                           qint64 conversation,
                           qint64 self_user,
                           QString const& title,
                           QString const& announcement,
                           bool join_approval,
                           QWidget* parent,
                           chat_widget& chat)
    : QDialog(parent),
      client_(client),
      chat_(chat),
      avatars_(&chat.avatars()),
      conversation_(conversation),
      self_user_(self_user),
      title_(title),
      announcement_(announcement)
{
    setObjectName(QStringLiteral("groupDialog"));
    setWindowTitle(QStringLiteral("群资料"));
    resize(chat_theme::metrics().dialog.medium_width, 650);
    setMinimumSize(chat_theme::metrics().group.min_width, chat_theme::metrics().group.min_height);
    auto* outer = new QVBoxLayout(this);
    frame_dialog(*this);
    outer->setContentsMargins(chat_theme::metrics().group.margins);
    outer->setSpacing(0);
    auto* title_bar = outer->menuBar();
    auto* title_row = qobject_cast<QHBoxLayout*>(title_bar->layout());
    back_ = new QToolButton(title_bar);
    back_->setObjectName(QStringLiteral("groupProfileBack"));
    back_->setAccessibleName(QStringLiteral("返回群资料"));
    back_->setToolTip(QStringLiteral("返回群资料"));
    back_->setProperty("navigationTool", true);
    insert_before_title(*title_row, *findChild<QLabel*>(QStringLiteral("dialogTitle")), *back_);
    auto refresh_header = [this]
    {
        auto const& sizes = chat_theme::metrics();
        back_->setFixedSize(sizes.group.header_button, sizes.group.header_button);
        back_->setIconSize(sizes.icon.action_size());
        back_->setIcon(svg_icon(u"back", themed("popup_title_icon"), sizes.icon.action_size()));
        findChild<QLabel*>(QStringLiteral("dialogTitle"))->setFixedHeight(sizes.group.title_height);
    };
    refresh_header();
    connect(&theme_manager::instance(), &theme_manager::changed, this, refresh_header);

    pages_ = new QStackedWidget(this);
    pages_->setObjectName(QStringLiteral("groupProfilePages"));
    outer->addWidget(pages_, 1);
    setup_join_requests();
    setup_overview();
    setup_management(join_approval);
    pages_->addWidget(management_scroll_);
    governance_ = new group_governance_view(client_, conversation_, pages_);
    pages_->addWidget(governance_);
    connect(back_, &QToolButton::clicked, this, [this] {
        if (pages_->currentWidget() == governance_)
        {
            show_page(management_scroll_);
        }
        else
        {
            show_page(overview_scroll_);
        }
    });
    connect(pages_, &QStackedWidget::currentChanged, this, &group_dialog::update_title);
    connect(overview_scroll_->verticalScrollBar(), &QScrollBar::valueChanged, this, &group_dialog::update_title);
    toast_ = new toast(*this);
    update_title();
    connect_member_actions();
    connect_approval_actions();
    connect_group_settings();
    speech_expiry_ = new QTimer(this);
    speech_expiry_->setSingleShot(true);
    speech_expiry_->setTimerType(Qt::PreciseTimer);
    connect(speech_expiry_,
            &QTimer::timeout,
            this,
            [this]
            {
                refresh_speech();
                update_actions();
            });
    update_actions();
    setFocus(Qt::OtherFocusReason);
}

void group_dialog::show_page(QWidget* page)
{
    if (pages_->currentWidget() == page)
    {
        return;
    }
    if (pages_->currentWidget() == overview_scroll_)
    {
        auto* focused = focusWidget();
        overview_focus_ = focused && overview_scroll_->isAncestorOf(focused) ? focused : nullptr;
    }
    setFocus(Qt::OtherFocusReason);
    pages_->setCurrentWidget(page);
    if (page == overview_scroll_ && overview_focus_ && overview_focus_->isVisible() && overview_focus_->isEnabled())
    {
        overview_focus_->setFocus(Qt::OtherFocusReason);
    }
}

void group_dialog::update_title()
{
    auto* current = pages_->currentWidget();
    auto* label = findChild<QLabel*>(QStringLiteral("dialogTitle"));
    back_->setVisible(current != overview_scroll_);
    if (current == overview_scroll_)
    {
        auto const header_bottom = overview_count_->mapTo(overview_scroll_->widget(), overview_count_->rect().bottomLeft()).y();
        const bool scrolled = overview_scroll_->verticalScrollBar()->value() >= header_bottom;
        auto const& sizes = chat_theme::metrics();
        auto const room = label->parentWidget()->contentsRect().width() - 2 * (sizes.dialog.close_button + sizes.group.header_button);
        auto const heading = label->fontMetrics().elidedText(title_, Qt::ElideRight, room);
        set_dialog_title(*label, scrolled ? heading + u'\n' + overview_count_->text() : QString{});
    }
    else
    {
        set_dialog_title(*label, current == management_scroll_ ? QStringLiteral("群管理")
                                 : current == governance_      ? QStringLiteral("邀请、封禁与日志")
                                                               : QStringLiteral("入群申请"));
    }
}

void group_dialog::setup_overview()
{
    auto* overview_scroll = overview_scroll_ = new QScrollArea(pages_);
    overview_scroll->setObjectName(QStringLiteral("groupOverviewScroll"));
    overview_scroll->setWidgetResizable(true);
    overview_scroll->setFrameShape(QFrame::NoFrame);
    overview_scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* overview = new QWidget(overview_scroll);
    overview->setObjectName(QStringLiteral("profileContent"));
    overview_scroll->setWidget(overview);
    auto* page_layout = new QVBoxLayout(overview);
    page_layout->setContentsMargins(0, 0, 0, 0);
    page_layout->setSpacing(0);
    auto* identity = new QFrame(overview);
    identity->setObjectName(QStringLiteral("profileHeaderSection"));
    auto* identity_layout = new QVBoxLayout(identity);
    identity_layout->setContentsMargins(chat_theme::metrics().group.identity_margins);
    identity_layout->setSpacing(chat_theme::metrics().group.identity_spacing);
    overview_avatar_ = new QLabel(identity);
    overview_avatar_->setObjectName(QStringLiteral("groupOverviewAvatar"));
    overview_avatar_->setFixedSize(chat_theme::metrics().profile.avatar, chat_theme::metrics().profile.avatar);
    overview_avatar_->setPixmap(
        avatar_icon(title_, chat_theme::metrics().profile.avatar, {}, conversation_).pixmap(chat_theme::metrics().profile.avatar));
    identity_layout->addWidget(overview_avatar_, 0, Qt::AlignHCenter);
    overview_title_ = new QLabel(title_, identity);
    overview_title_->setObjectName(QStringLiteral("groupOverviewTitle"));
    overview_title_->setTextFormat(Qt::PlainText);
    overview_title_->setWordWrap(true);
    overview_title_->setAlignment(Qt::AlignCenter);
    identity_layout->addWidget(overview_title_);
    overview_count_ = new QLabel(QStringLiteral("正在加载成员…"), identity);
    overview_count_->setObjectName(QStringLiteral("groupOverviewCount"));
    overview_count_->setAlignment(Qt::AlignCenter);
    identity_layout->addWidget(overview_count_);

    auto* quick = new QHBoxLayout;
    quick->setSpacing(chat_theme::metrics().group.quick_spacing);
    notification_ = profile_action(identity, QStringLiteral("静音"), {});
    notification_->setObjectName(QStringLiteral("groupNotificationButton"));
    leave_button_ = profile_action(identity, QStringLiteral("退出群聊"), u"logout", true);
    leave_button_->setObjectName(QStringLiteral("groupLeaveButton"));
    management_button_ = profile_action(identity, QStringLiteral("群管理"), u"settings");
    management_button_->setObjectName(QStringLiteral("groupManageButton"));
    for (auto* action : {notification_, leave_button_, management_button_})
    {
        quick->addWidget(action, 1);
    }
    identity_layout->addLayout(quick);
    page_layout->addWidget(identity);
    auto* body = new QWidget(overview);
    auto* overview_layout = new QVBoxLayout(body);
    overview_layout->setContentsMargins(chat_theme::metrics().group.overview_margins);
    overview_layout->setSpacing(chat_theme::metrics().group.overview_spacing);
    page_layout->addWidget(body, 1);
    connect(notification_,
            &QToolButton::clicked,
            this,
            [this]
            {
                if (auto const room = chat_.conversation(conversation_))
                {
                    client_.set_notification_level(
                        conversation_, !room->muted() ? chat::notification_level::kMuted : chat::notification_level::kAll, 0);
                }
            });
    connect(management_button_, &QToolButton::clicked, this, [this] { show_page(management_scroll_); });
    connect(&theme_manager::instance(), &theme_manager::changed, this, &group_dialog::refresh_notifications);
    connect(&chat_, &chat_widget::notification_expired, this, &group_dialog::refresh_notifications);
    refresh_notifications();
    details_ = new QFrame(body);
    details_->setObjectName(QStringLiteral("profileInfoSection"));
    auto* details_layout = new QVBoxLayout(details_);
    details_layout->setContentsMargins(chat_theme::metrics().group.details_margins);
    details_layout->setSpacing(chat_theme::metrics().group.details_spacing);
    overview_layout->addWidget(details_);
    description_ = new QLabel(details_);
    description_->setObjectName(QStringLiteral("groupDescription"));
    description_->setTextFormat(Qt::PlainText);
    description_->setWordWrap(true);
    description_heading_ = new QLabel(QStringLiteral("群简介"), details_);
    description_heading_->setObjectName(QStringLiteral("groupSectionHeading"));
    details_layout->addWidget(description_heading_);
    details_layout->addWidget(description_);
    description_heading_->hide();
    description_->hide();
    if (avatars_)
    {
        connect(avatars_,
                &avatar_cache::changed,
                this,
                [this](qint64 key)
                {
                    if (key == -conversation_)
                    {
                        overview_avatar_->setPixmap(avatar_icon(title_, chat_theme::metrics().profile.avatar, avatars_->image(key), conversation_)
                                                        .pixmap(chat_theme::metrics().profile.avatar));
                    }
                });
    }
    auto* announcement_heading = announcement_heading_ = new QLabel(QStringLiteral("群公告"), details_);
    announcement_heading->setObjectName(QStringLiteral("groupSectionHeading"));
    details_layout->addWidget(announcement_heading);
    announcement_heading_->setVisible(!announcement_.isEmpty());
    overview_announcement_ = new QLabel(announcement_, details_);
    overview_announcement_->setObjectName(QStringLiteral("groupOverviewAnnouncement"));
    overview_announcement_->setVisible(!announcement_.isEmpty());
    overview_announcement_->setTextFormat(Qt::PlainText);
    overview_announcement_->setWordWrap(true);
    overview_announcement_->setMinimumWidth(1);
    overview_announcement_->setMaximumHeight(chat_theme::metrics().group.announcement_max_height);
    overview_announcement_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    details_layout->addWidget(overview_announcement_);
    read_announcement_button_ = new QPushButton(QStringLiteral("查看完整公告"), details_);
    read_announcement_button_->setObjectName(QStringLiteral("groupReadAnnouncementButton"));
    read_announcement_button_->hide();
    details_layout->addWidget(read_announcement_button_, 0, Qt::AlignLeft);
    overview_announcement_->installEventFilter(this);
    connect(read_announcement_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                QDialog dialog(this);
                dialog.setObjectName(QStringLiteral("groupAnnouncementDialog"));
                dialog.setWindowTitle(QStringLiteral("群公告"));
                dialog.resize(chat_theme::metrics().dialog.medium_width, 400);
                auto* layout = new QVBoxLayout(&dialog);
                frame_dialog(dialog);
                layout->setContentsMargins(chat_theme::metrics().dialog.padding,
                                           chat_theme::metrics().dialog.padding,
                                           chat_theme::metrics().dialog.padding,
                                           chat_theme::metrics().dialog.padding);
                layout->setSpacing(chat_theme::metrics().dialog.spacing);
                auto* text = new QPlainTextEdit(announcement_, &dialog);
                text->setReadOnly(true);
                text->setTextInteractionFlags(Qt::TextSelectableByMouse | Qt::TextSelectableByKeyboard);
                layout->addWidget(text);
                dialog.exec();
            });
    overview_pin_ = new pinned_message_button(details_);
    overview_pin_->setObjectName(QStringLiteral("groupOverviewPinned"));
    overview_pin_->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    overview_pin_->setText(QStringLiteral("查看置顶消息"));
    overview_pin_->hide();
    connect(overview_pin_,
            &QPushButton::clicked,
            this,
            [this]
            {
                if (pin_id_ > cleared_through_)
                {
                    emit pinned_requested(pin_id_);
                }
            });
    details_layout->addWidget(overview_pin_);
    overview_invite_ = new QLabel(details_);
    overview_invite_->setObjectName(QStringLiteral("groupOverviewInvite"));
    overview_invite_->setTextFormat(Qt::PlainText);
    overview_invite_->setWordWrap(true);
    overview_invite_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    auto* invite_overview_row = new QHBoxLayout;
    invite_overview_row->setSpacing(chat_theme::metrics().dialog.spacing);
    invite_overview_row->addWidget(overview_invite_);
    overview_copy_invite_ = new QPushButton(QStringLiteral("复制邀请码"), details_);
    overview_copy_invite_->setObjectName(QStringLiteral("groupOverviewCopyInvite"));
    overview_copy_invite_->setAutoDefault(false);
    invite_overview_row->addWidget(overview_copy_invite_);
    invite_overview_row->addStretch();
    details_layout->addLayout(invite_overview_row);

    auto* history = new profile_media(client_, chat_, body);
    overview_layout->addWidget(history);
    connect(history, &profile_media::history_requested, this, &group_dialog::history_requested);
    history->set_conversation(conversation_);
    requests_button_ = profile_entry(body, QStringLiteral("入群申请"), u"user-plus");
    requests_button_->setObjectName(QStringLiteral("groupRequestsEntry"));
    overview_layout->addWidget(requests_button_);
    connect(requests_button_, &QPushButton::clicked, this, [this] { show_page(requests_); });
    setup_members(overview_layout);
    overview_layout->addStretch();
    pages_->insertWidget(0, overview_scroll);
    pages_->setCurrentWidget(overview_scroll);
}

void group_dialog::refresh_notifications()
{
    auto const room = chat_.conversation(conversation_);
    display_notification_action(*notification_, room && room->muted());
}

void group_dialog::setup_management(bool join_approval)
{
    management_scroll_ = new QScrollArea(pages_);
    management_scroll_->setObjectName(QStringLiteral("groupManagementScroll"));
    management_scroll_->setWidgetResizable(true);
    management_scroll_->setFrameShape(QFrame::NoFrame);
    management_scroll_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* management = new QWidget(management_scroll_);
    management_scroll_->setWidget(management);
    auto* layout = new QVBoxLayout(management);
    layout->setContentsMargins(chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding,
                               chat_theme::metrics().dialog.padding);
    layout->setSpacing(chat_theme::metrics().dialog.spacing);
    auto* name_heading = new QLabel(QStringLiteral("群资料"), management);
    name_heading->setObjectName(QStringLiteral("groupSectionHeading"));
    layout->addWidget(name_heading);
    auto* name_row = new QHBoxLayout;
    title_edit_ = new QLineEdit(title_, this);
    title_edit_->setObjectName(QStringLiteral("groupTitleEdit"));
    title_edit_->setPlaceholderText(QStringLiteral("群名称"));
    title_edit_->setAccessibleName(QStringLiteral("群名称"));
    name_row->addWidget(title_edit_, 1);
    rename_button_ = new QPushButton(QStringLiteral("保存群名"), this);
    rename_button_->setObjectName(QStringLiteral("groupRenameButton"));
    rename_button_->setProperty("primary", true);
    rename_button_->setAutoDefault(false);
    name_row->addWidget(rename_button_);
    layout->addLayout(name_row);
    auto* profile_actions = new QVBoxLayout;
    profile_actions->setSpacing(0);
    edit_description_ = profile_entry(management, QStringLiteral("编辑简介"), u"chat", false, true);
    change_avatar_ = profile_entry(management, QStringLiteral("更换群头像"), u"image");
    clear_avatar_ = profile_entry(management, QStringLiteral("清除群头像"), u"user-minus", true);
    change_avatar_->setObjectName(QStringLiteral("changeGroupAvatar"));
    clear_avatar_->setObjectName(QStringLiteral("clearGroupAvatar"));
    edit_description_->setObjectName(QStringLiteral("editGroupDescription"));
    for (auto* button : {edit_description_, change_avatar_, clear_avatar_})
    {
        profile_actions->addWidget(button);
    }
    layout->addLayout(profile_actions);
    connect(edit_description_,
            &QPushButton::clicked,
            this,
            [this]
            {
                bool ok = false;
                auto text = prompt_text(this,
                                        QStringLiteral("群简介"),
                                        QStringLiteral("最多 %1 个字符").arg(chat::kMaxGroupDescriptionLength),
                                        description_->text(),
                                        ok,
                                        true);
                if (ok)
                {
                    client_.set_group_description(conversation_, std::move(text));
                }
            });
    connect(change_avatar_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto image = choose_avatar(this);
                if (!image)
                {
                    toast_->show_message(image.error(), toast_kind::kError);
                }
                else if (!image->isEmpty())
                {
                    client_.set_group_avatar(conversation_, std::move(*image));
                }
            });
    connect(clear_avatar_, &QPushButton::clicked, this, [this] { client_.set_group_avatar(conversation_, {}); });
    auto* edit_announcement_heading = new QLabel(QStringLiteral("群公告 · 纯文本，最多 %1 KiB").arg(chat::kMaxGroupNoticeBytes / 1024), management);
    edit_announcement_heading->setObjectName(QStringLiteral("groupSectionHeading"));
    layout->addWidget(edit_announcement_heading);
    announcement_edit_ = new QPlainTextEdit(announcement_, this);
    announcement_edit_->setObjectName(QStringLiteral("groupAnnouncementEdit"));
    announcement_edit_->setPlaceholderText(QStringLiteral("暂无公告"));
    announcement_edit_->setAccessibleName(QStringLiteral("群公告"));
    announcement_edit_->setFixedHeight(chat_theme::metrics().group.announcement_edit_height);
    layout->addWidget(announcement_edit_);
    auto* announcement_row = new QHBoxLayout;
    announcement_row->setSpacing(chat_theme::metrics().dialog.spacing);
    announcement_row->addStretch();
    announcement_button_ = new QPushButton(QStringLiteral("保存公告"), this);
    announcement_button_->setObjectName(QStringLiteral("groupAnnouncementButton"));
    announcement_button_->setProperty("primary", true);
    announcement_button_->setAutoDefault(false);
    announcement_row->addWidget(announcement_button_);
    clear_announcement_button_ = new QPushButton(QStringLiteral("清空公告"), this);
    clear_announcement_button_->setObjectName(QStringLiteral("groupClearAnnouncementButton"));
    clear_announcement_button_->setAutoDefault(false);
    announcement_row->addWidget(clear_announcement_button_);
    layout->addLayout(announcement_row);
    invite_controls_ = new QWidget(this);
    auto* invite_layout = new QVBoxLayout(invite_controls_);
    invite_layout->setContentsMargins(0, 0, 0, 0);
    invite_layout->setSpacing(chat_theme::metrics().dialog.spacing);
    auto* invite_heading = new QLabel(QStringLiteral("邀请码"), invite_controls_);
    invite_heading->setObjectName(QStringLiteral("groupSectionHeading"));
    invite_layout->addWidget(invite_heading);
    approval_ = new QCheckBox(QStringLiteral("通过邀请码加入需要审批"), invite_controls_);
    approval_->setObjectName(QStringLiteral("groupJoinApprovalCheck"));
    approval_->setChecked(join_approval);
    invite_layout->addWidget(approval_);
    invite_edit_ = new QLineEdit(invite_controls_);
    invite_edit_->setObjectName(QStringLiteral("groupInviteLinkEdit"));
    invite_edit_->setReadOnly(true);
    invite_edit_->setPlaceholderText(QStringLiteral("尚未生成邀请码"));
    invite_edit_->setAccessibleName(QStringLiteral("群邀请码"));
    invite_layout->addWidget(invite_edit_);
    auto* invite_row = new QHBoxLayout;
    invite_row->setSpacing(chat_theme::metrics().dialog.spacing);
    invite_row->addStretch();
    create_invite_button_ = new QPushButton(QStringLiteral("生成邀请码"), invite_controls_);
    create_invite_button_->setObjectName(QStringLiteral("groupCreateInviteButton"));
    copy_invite_button_ = new QPushButton(QStringLiteral("复制邀请码"), invite_controls_);
    copy_invite_button_->setObjectName(QStringLiteral("groupCopyInviteButton"));
    revoke_invite_button_ = new QPushButton(QStringLiteral("撤销邀请码"), invite_controls_);
    revoke_invite_button_->setObjectName(QStringLiteral("groupRevokeInviteButton"));
    for (auto* button : {create_invite_button_, copy_invite_button_, revoke_invite_button_})
    {
        button->setAutoDefault(false);
        invite_row->addWidget(button);
    }
    invite_layout->addLayout(invite_row);
    auto* governance = new QPushButton(QStringLiteral("邀请、封禁与日志"), invite_controls_);
    governance->setObjectName(QStringLiteral("groupGovernanceButton"));
    governance->setAutoDefault(false);
    invite_layout->addWidget(governance);
    connect(governance, &QPushButton::clicked, this, [this] {
        show_page(governance_);
        governance_->refresh();
    });
    layout->addWidget(invite_controls_);
    auto* permissions_heading = new QLabel(QStringLiteral("成员权限"), management);
    permissions_heading->setObjectName(QStringLiteral("groupSectionHeading"));
    layout->addWidget(permissions_heading);
    all_mute_ = new QCheckBox(QStringLiteral("全员禁言（仅限制普通成员）"), management);
    all_mute_->setObjectName(QStringLiteral("groupMuteAll"));
    layout->addWidget(all_mute_);
    dissolve_button_ = profile_entry(management, QStringLiteral("解散群聊"), u"logout", true);
    dissolve_button_->setObjectName(QStringLiteral("groupDissolveButton"));
    dissolve_button_->setAutoDefault(false);
    layout->addWidget(dissolve_button_);
    layout->addStretch();
}

void group_dialog::setup_members(QVBoxLayout* members_layout)
{
    auto* overview = members_layout->parentWidget();
    auto* header = new QHBoxLayout;
    auto* members_icon = new QLabel(overview);
    auto update_icon = [members_icon] { members_icon->setPixmap(svg_icon(u"groups", themed("text_secondary"), {23, 23}).pixmap(23, 23)); };
    update_icon();
    connect(&theme_manager::instance(), &theme_manager::changed, members_icon, update_icon);
    header->addWidget(members_icon);

    members_heading_ = new QLabel(QStringLiteral("成员"), overview);
    members_heading_->setObjectName(QStringLiteral("groupMembersTitle"));
    header->addWidget(members_heading_, 1);
    auto* search = new QToolButton(overview);
    search->setObjectName(QStringLiteral("groupMemberSearchButton"));
    search->setAccessibleName(QStringLiteral("搜索成员"));
    search->setToolTip(QStringLiteral("搜索成员"));
    search->setCheckable(true);
    search->setProperty("navigationTool", true);
    search->setFixedSize(chat_theme::metrics().group.header_button, chat_theme::metrics().group.header_button);
    search->setIconSize(chat_theme::metrics().icon.action_size());
    auto search_icon = [search] { search->setIcon(svg_icon(u"search", themed("text_secondary"), chat_theme::metrics().icon.action_size())); };
    search_icon();
    connect(&theme_manager::instance(), &theme_manager::changed, search, search_icon);
    header->addWidget(search);
    invite_button_ = new QToolButton(overview);
    invite_button_->setObjectName(QStringLiteral("groupInviteButton"));
    invite_button_->setAccessibleName(QStringLiteral("邀请好友"));
    invite_button_->setToolTip(QStringLiteral("邀请好友"));
    invite_button_->setProperty("navigationTool", true);
    invite_button_->setFixedSize(chat_theme::metrics().group.header_button, chat_theme::metrics().group.header_button);
    invite_button_->setIconSize(chat_theme::metrics().icon.action_size());
    auto invite_icon = [this]
    { invite_button_->setIcon(svg_icon(u"user-plus", themed("text_secondary"), chat_theme::metrics().icon.action_size())); };
    invite_icon();
    connect(&theme_manager::instance(), &theme_manager::changed, invite_button_, invite_icon);
    header->addWidget(invite_button_);
    members_layout->addLayout(header);
    list_ = new QListWidget(overview);
    list_->setObjectName(QStringLiteral("groupMembersList"));
    list_->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->setFixedHeight(0);
    members_empty_ = new empty_state(*list_->viewport(), QStringLiteral("groupMembersEmpty"));
    auto* delegate = new user_delegate(list_, {}, user_delegate::layout::kMember);
    list_->setItemDelegate(delegate);
    list_->setUniformItemSizes(true);
    list_->setFrameShape(QFrame::NoFrame);
    list_->setVerticalScrollMode(QAbstractItemView::ScrollPerPixel);
    smooth_scroll::attach(*list_);
    list_->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    list_->setMouseTracking(true);
    list_->installEventFilter(this);
    list_->viewport()->installEventFilter(this);
    connect(delegate,
            &user_delegate::avatar_clicked,
            this,
            [this](QModelIndex const& index)
            {
                auto* item = list_->item(index.row());
                emit user_requested(item->data(Qt::UserRole).toLongLong(), item->text());
            });
    list_->setAccessibleName(QStringLiteral("群成员"));
    if (avatars_)
    {
        connect(avatars_,
                &avatar_cache::changed,
                this,
                [this](qint64 user)
                {
                    for (int row = 0; row < list_->count(); ++row)
                    {
                        auto* item = list_->item(row);
                        if (item->data(Qt::UserRole).toLongLong() == user)
                        {
                            item->setData(Qt::DecorationRole, avatars_->image(user));
                        }
                    }
                });
    }
    member_search_ = new QLineEdit(overview);
    style_search_field(*member_search_);
    member_search_->setPlaceholderText(QStringLiteral("搜索成员"));
    member_search_->setObjectName(QStringLiteral("groupMemberSearch"));
    member_search_->hide();
    members_layout->addWidget(member_search_);
    auto reveal_search = [this]
    {
        QTimer::singleShot(0,
                           this,
                           [this]
                           {
                               if (member_search_->isVisible() && member_search_->hasFocus())
                               {
                                   auto* last = members_empty_->isVisible() ? static_cast<QWidget*>(list_) : member_search_;
                                   auto const bottom = last->mapTo(overview_scroll_->widget(), last->rect().bottomLeft());
                                   overview_scroll_->ensureVisible(0, bottom.y(), 0, 6);
                               }
                           });
    };
    connect(search,
            &QToolButton::toggled,
            this,
            [this, search, reveal_search](bool on)
            {
                if (on)
                {
                    member_search_->show();
                    member_search_->setFocus(Qt::ShortcutFocusReason);
                    reveal_search();
                }
                else
                {
                    if (member_search_->hasFocus())
                    {
                        search->setFocus(Qt::OtherFocusReason);
                    }
                    member_search_->hide();
                    member_search_->clear();
                }
            });
    auto* close_search = new QShortcut(QKeySequence(Qt::Key_Escape), member_search_);
    close_search->setContext(Qt::WidgetShortcut);
    connect(close_search, &QShortcut::activated, search, [search] { search->setChecked(false); });
    connect(member_search_, &QLineEdit::textChanged, this, &group_dialog::filter_members);
    connect(member_search_, &QLineEdit::textChanged, this, reveal_search);
    members_layout->addWidget(list_);
    connect(list_,
            &QListWidget::currentItemChanged,
            this,
            [this](QListWidgetItem* item)
            {
                if (item && list_->hasFocus())
                {
                    auto const point = list_->mapTo(overview_scroll_->widget(), list_->visualItemRect(item).center());
                    overview_scroll_->ensureVisible(point.x(), point.y(), 0, chat_theme::metrics().list.member_row_height / 2);
                }
            });
    admin_button_ = new QPushButton(QStringLiteral("设为管理员"), this);
    admin_button_->setObjectName(QStringLiteral("groupAdminButton"));
    admin_button_->setAutoDefault(false);
    transfer_button_ = new QPushButton(QStringLiteral("转让群主"), this);
    transfer_button_->setObjectName(QStringLiteral("groupTransferButton"));
    transfer_button_->setAutoDefault(false);
    admin_button_->hide();
    transfer_button_->hide();
    remove_button_ = new QPushButton(QStringLiteral("移除成员"), this);
    remove_button_->setObjectName(QStringLiteral("groupRemoveButton"));
    remove_button_->setAutoDefault(false);
    remove_button_->hide();
    member_mute_button_ = new QPushButton(QStringLiteral("成员禁言"), this);
    member_mute_button_->setObjectName(QStringLiteral("groupMemberMuteButton"));
    member_mute_button_->hide();
    ban_button_ = new QPushButton(QStringLiteral("封禁成员"), this);
    ban_button_->setObjectName(QStringLiteral("groupBanButton"));
    ban_button_->setAutoDefault(false);
    ban_button_->hide();
}

void group_dialog::setup_join_requests()
{
    requests_ = new join_requests_view(*avatars_, false, pages_);
    requests_->set_groups({{conversation_, title_}});
    pages_->addWidget(requests_);
    connect(requests_, &join_requests_view::user_requested, this, &group_dialog::user_requested);
    connect(requests_,
            &join_requests_view::response_requested,
            this,
            [this](qint64, qint64 user, bool accept) { client_.respond_group_join_request(conversation_, user, accept); });
    connect(requests_,
            &join_requests_view::more_requested,
            this,
            [this](qint64, qint64 before) { client_.get_group_join_requests(conversation_, before); });
}

void group_dialog::connect_member_actions()
{
    connect(list_, &QListWidget::currentRowChanged, this, [this] { update_actions(); });
    list_->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(list_, &QWidget::customContextMenuRequested, this, [this](QPoint point) { show_member_menu(point, point, false); });
    connect(static_cast<user_delegate*>(list_->itemDelegate()),
            &user_delegate::menu_requested,
            this,
            [this](QModelIndex const& index, QPoint anchor) { show_member_menu(list_->visualRect(index).center(), anchor, true); });
    connect(list_,
            &QListWidget::itemDoubleClicked,
            this,
            [this](QListWidgetItem* item)
            {
                auto const row = list_->row(item);
                if (row >= 0 && row < members_.size())
                {
                    emit user_requested(members_[row].id, members_[row].username);
                }
            });
    connect(admin_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto const row = list_->currentRow();
                if (row < 0 || row >= members_.size() || !admin_button_->isEnabled())
                {
                    return;
                }
                begin_action();
                client_.set_group_admin(conversation_, members_[row].id, members_[row].role != chat::member_role::kAdmin);
            });
    connect(transfer_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto const row = list_->currentRow();
                auto const target = members_[row];
                if (confirm_action(this,
                                   QStringLiteral("转让群主"),
                                   QStringLiteral("将群主转让给 %1？你将成为管理员，之后可以退出群聊。").arg(target.username),
                                   QStringLiteral("转让群主")))
                {
                    begin_action();
                    client_.transfer_group_owner(conversation_, target.id);
                }
            });
    connect(ban_button_, &QPushButton::clicked, this, [this] {
        auto const row = list_->currentRow();
        if (row < 0 || row >= members_.size() || !ban_button_->isEnabled())
        {
            return;
        }
        auto const target = members_[row];
        if (confirm_action(this, QStringLiteral("封禁成员"), QStringLiteral("将 %1 移出群聊？解除封禁前，对方无法重新加入。").arg(target.username),
                           QStringLiteral("封禁成员")))
        {
            begin_action();
            chat::group_management request;
            request.conversation = conversation_;
            request.action = "ban";
            request.user = target.id;
            client_.manage_group(std::move(request));
        }
    });
    connect(remove_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto const row = list_->currentRow();
                auto const target = members_[row];
                if (confirm_action(this,
                                   QStringLiteral("移除成员"),
                                   QStringLiteral("将 %1 移出群聊？对方将无法继续访问群，重新加入需要邀请。").arg(target.username),
                                   QStringLiteral("移除成员")))
                {
                    begin_action();
                    client_.remove_group_member(conversation_, target.id);
                }
            });
    connect(invite_button_,
            &QToolButton::clicked,
            this,
            [this]
            {
                create_group_dialog dialog(this, true);
                QList<user_data> candidates;
                for (auto const& contact : contacts_)
                {
                    if (std::ranges::find(members_, contact.id, &member_data::id) == members_.end())
                    {
                        candidates.push_back(contact);
                    }
                }
                if (candidates.isEmpty())
                {
                    toast_->show_message(QStringLiteral("没有可邀请的好友"), toast_kind::kInfo);
                    return;
                }
                dialog.set_candidates(candidates, avatars_);
                if (dialog.exec() != QDialog::Accepted)
                {
                    return;
                }
                auto ids = dialog.selected_members();
                if (!ids.isEmpty())
                {
                    begin_action();
                    client_.invite_group_members(conversation_, std::move(ids));
                }
            });
    connect(member_mute_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                auto const row = list_->currentRow();
                if (row < 0 || row >= members_.size())
                {
                    return;
                }
                auto const target = members_[row];
                QStringList const choices{QStringLiteral("解除禁言"),
                                          QStringLiteral("10 分钟"),
                                          QStringLiteral("1 小时"),
                                          QStringLiteral("24 小时"),
                                          QStringLiteral("永久禁言")};
                constexpr qint64 kSeconds[] = {0, 600, 3600, 86400, -1};
                QInputDialog dialog(this);
                dialog.setWindowTitle(QStringLiteral("成员禁言"));
                dialog.setLabelText(target.username);
                dialog.setComboBoxItems(choices);
                dialog.setTextValue(choices[1]);
                dialog.setOkButtonText(QStringLiteral("确定"));
                dialog.setCancelButtonText(QStringLiteral("取消"));
                frame_dialog(dialog, false);
                bool const accepted = dialog.exec() == QDialog::Accepted;
                auto const selection = dialog.textValue();
                auto const choice = choices.indexOf(selection);
                if (accepted && choice >= 0 && available_)
                {
                    begin_action();
                    client_.set_group_member_mute(conversation_, target.id, kSeconds[choice]);
                }
            });
    connect(all_mute_,
            &QCheckBox::clicked,
            this,
            [this](bool muted)
            {
                all_mute_->setChecked(group_muted_);
                begin_action();
                client_.set_group_mute(conversation_, muted);
            });
    connect(dissolve_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                if (confirm_action(this,
                                   QStringLiteral("解散群聊"),
                                   QStringLiteral("解散后所有成员将无法通过 Chat 访问这个群的聊天记录，且不能再加入。确定解散？"),
                                   QStringLiteral("解散群聊")) &&
                    available_)
                {
                    begin_action();
                    client_.dissolve_group(conversation_);
                }
            });
    connect(
        leave_button_,
        &QToolButton::clicked,
        this,
        [this]
        {
            if (confirm_action(
                    this, QStringLiteral("退出群聊"), QStringLiteral("退出后将无法访问本群的聊天记录。确定退出群聊？"), QStringLiteral("退出群聊")))
            {
                begin_action();
                client_.leave_group(conversation_);
            }
        });
}

void group_dialog::connect_approval_actions()
{
    connect(approval_,
            &QCheckBox::clicked,
            this,
            [this](bool required)
            {
                approval_->setChecked(!required);
                begin_action();
                client_.set_group_join_approval(conversation_, required);
            });
}

void group_dialog::connect_group_settings()
{
    connect(title_edit_, &QLineEdit::textChanged, this, [this] { update_actions(); });
    connect(announcement_edit_, &QPlainTextEdit::textChanged, this, [this] { update_actions(); });
    connect(create_invite_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                begin_action();
                client_.group_invite(conversation_, true);
            });
    connect(revoke_invite_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                begin_action();
                client_.group_invite(conversation_, false);
            });
    connect(copy_invite_button_, &QPushButton::clicked, this, [this] { QGuiApplication::clipboard()->setText(invite_edit_->text()); });
    connect(overview_copy_invite_,
            &QPushButton::clicked,
            this,
            [this]
            {
                if (!invite_edit_->text().isEmpty())
                {
                    QGuiApplication::clipboard()->setText(invite_edit_->text());
                    toast_->show_message(QStringLiteral("邀请码已复制"), toast_kind::kInfo);
                    return;
                }
                copy_after_create_ = true;
                begin_action();
                client_.group_invite(conversation_, true);
            });
    connect(announcement_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                begin_action();
                auto const text = announcement_edit_->toPlainText();
                if (chat::text_is_blank(text.toUtf8().toStdString()))
                {
                    announcement_edit_->clear();
                    client_.set_group_announcement(conversation_, {});
                }
                else
                {
                    client_.set_group_announcement(conversation_, text);
                }
            });
    connect(clear_announcement_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                announcement_edit_->clear();
                begin_action();
                client_.set_group_announcement(conversation_, {});
            });
    connect(rename_button_,
            &QPushButton::clicked,
            this,
            [this]
            {
                begin_action();
                client_.rename_group(conversation_, title_edit_->text());
            });
}

void group_dialog::update_announcement_preview()
{
    read_announcement_button_->setVisible(
        !announcement_.isEmpty() && (overview_announcement_->heightForWidth(overview_announcement_->width()) > overview_announcement_->height() ||
                                     overview_announcement_->minimumSizeHint().width() > overview_announcement_->width()));
}

bool group_dialog::eventFilter(QObject* object, QEvent* event)
{
    if (object == overview_announcement_)
    {
        switch (event->type())
        {
            case QEvent::Resize:
            case QEvent::Show:
            case QEvent::FontChange:
            case QEvent::StyleChange:
            case QEvent::ContentsRectChange:
                QTimer::singleShot(0, this, &group_dialog::update_announcement_preview);
                break;
            default:
                break;
        }
        return QDialog::eventFilter(object, event);
    }
    if (event->type() == QEvent::Resize && object == list_->viewport())
    {
        QTimer::singleShot(0,
                           list_,
                           [this]
                           {
                               if (list_->hasFocus() && list_->currentItem())
                               {
                                   list_->scrollToItem(list_->currentItem());
                               }
                           });
    }
    if (event->type() == QEvent::KeyPress && object == list_)
    {
        auto* key = static_cast<QKeyEvent*>(event);
        if (key->key() == Qt::Key_Return || key->key() == Qt::Key_Enter)
        {
            auto* item = list_->currentItem();
            if (item)
            {
                emit user_requested(item->data(Qt::UserRole).toLongLong(), item->text());
            }
            return true;
        }
    }
    return QDialog::eventFilter(object, event);
}

void group_dialog::set_members(qint64 conversation, QList<member_data> members, QString const& error)
{
    if (conversation != conversation_)
    {
        return;
    }
    if (!error.isEmpty())
    {
        set_error(error);
        return;
    }
    auto const row = list_->currentRow();
    auto const selected = row >= 0 && row < members_.size() ? members_[row].id : 0;
    members_ = std::move(members);
    std::ranges::stable_sort(members_,
                             [](auto const& a, auto const& b)
                             {
                                 if (a.role != b.role)
                                 {
                                     return static_cast<int>(a.role) > static_cast<int>(b.role);
                                 }
                                 return natural_less(a.display_name(), b.display_name());
                             });
    list_->clear();
    overview_count_->setText(QStringLiteral("%1 位成员").arg(members_.size()));
    members_heading_->setText(overview_count_->text());
    for (auto const& member : members_)
    {
        if (avatars_)
        {
            avatars_->observe(member.id, member.avatar);
        }
        auto* item = new QListWidgetItem(member.display_name(), list_);
        item->setData(Qt::UserRole, member.id);
        item->setData(Qt::DecorationRole, avatars_ ? avatars_->image(member.id) : QPixmap{});
        if (member.id == selected)
        {
            list_->setCurrentItem(item);
        }
    }
    filter_members();
    update_title();
    available_ = true;
    refresh_speech();
    update_actions();
    auto const self = std::find_if(members_.begin(), members_.end(), [this](auto const& member) { return member.id == self_user_; });
    if (self != members_.end() && self->role != chat::member_role::kMember)
    {
        if (open_requests_)
        {
            show_page(requests_);
        }
        client_.group_invite(conversation_, std::nullopt);
        refresh_requests();
    }
    open_requests_ = false;
}

void group_dialog::finish_action(qint64 conversation, bool left, QString const& error)
{
    if (conversation != conversation_)
    {
        return;
    }
    if (left)
    {
        accept();
        return;
    }
    pending_ = false;
    if (!error.isEmpty())
    {
        toast_->show_message(error, toast_kind::kError);
    }
    update_actions();
}

void group_dialog::show_member_menu(QPoint point, QPoint popup, bool right_aligned)
{
    if (auto* item = list_->itemAt(point))
    {
        list_->setCurrentItem(item);
    }
    if (!list_->currentItem())
    {
        return;
    }
    update_actions();
    QMenu menu(this);
    auto const target = members_[list_->currentRow()].id;
    menu.addAction(QStringLiteral("个人资料"),
                   [this, target]
                   {
                       auto found = std::find_if(members_.begin(), members_.end(), [target](auto const& member) { return member.id == target; });
                       if (found != members_.end())
                       {
                           emit user_requested(found->id, found->username);
                       }
                   });
    for (auto* button : {admin_button_, transfer_button_, remove_button_, member_mute_button_, ban_button_})
    {
        if (button->isEnabled())
        {
            auto const label = button->text();
            menu.addAction(label,
                           [this, target, button, label]
                           {
                               auto found =
                                   std::find_if(members_.begin(), members_.end(), [target](auto const& member) { return member.id == target; });
                               if (found == members_.end())
                               {
                                   return;
                               }
                               list_->setCurrentRow(static_cast<int>(std::distance(members_.begin(), found)));
                               update_actions();
                               if (button->isEnabled() && button->text() == label)
                               {
                                   button->click();
                               }
                           });
        }
    }
    auto position = list_->viewport()->mapToGlobal(popup);
    if (right_aligned)
    {
        position.rx() -= menu.sizeHint().width();
    }
    menu.exec(position);
}

void group_dialog::filter_members()
{
    auto const query = member_search_->text().trimmed();
    for (int i = 0; i < members_.size(); ++i)
    {
        auto const& m = members_[i];
        auto* row = list_->item(i);

        row->setHidden(!query.isEmpty() && !m.username.contains(query, Qt::CaseInsensitive) && !m.nickname.contains(query, Qt::CaseInsensitive) &&
                       !m.remark.contains(query, Qt::CaseInsensitive));
        if (row->isHidden() && row == list_->currentItem())
        {
            list_->setCurrentRow(-1);
        }
    }
    auto count = 0;
    for (int i = 0; i < list_->count(); ++i)
    {
        count += !list_->item(i)->isHidden();
    }
    const bool empty_search = !query.isEmpty() && !count;
    list_->setFixedHeight(empty_search ? 70 : count * chat_theme::metrics().list.member_row_height);
    members_empty_->set_message(empty_search ? QStringLiteral("未找到成员") : QString{});
    update_actions();
}

void group_dialog::set_contacts(QList<user_data> contacts, QString const& error)
{
    contacts_ready_ = error.isEmpty();
    contacts_ = std::move(contacts);
    if (contacts_ready_)
    {
        for (int i = 0; i < members_.size(); ++i)
        {
            auto& m = members_[i];
            auto friend_it = std::ranges::find(contacts_, m.id, &user_data::id);
            auto remark = friend_it == contacts_.end() ? QString{} : friend_it->remark;
            if (remark == m.remark)
            {
                continue;
            }
            m.remark = std::move(remark);
            list_->item(i)->setText(m.display_name());
            list_->item(i)->setStatusTip({});
        }
        filter_members();
        refresh_speech();
    }
    if (!error.isEmpty())
    {
        toast_->show_message(error, toast_kind::kError);
    }
    update_actions();
}

void group_dialog::set_conversation(std::optional<conversation_data> const& found)
{
    if (!found)
    {
        reject();
        return;
    }
    description_->setText(found->description);
    description_->setVisible(!found->description.isEmpty());
    description_heading_->setVisible(!found->description.isEmpty());
    refresh_notifications();
    if (avatars_)
    {
        avatars_->observe(-conversation_, found->avatar);
    }
    overview_avatar_->setPixmap(
        avatar_icon(found->username, chat_theme::metrics().profile.avatar, avatars_ ? avatars_->image(-conversation_) : QPixmap{}, conversation_)
            .pixmap(chat_theme::metrics().profile.avatar));
    if (title_ != found->username)
    {
        auto const modified = title_edit_->text() != title_;
        title_ = found->username;
        if (!modified)
        {
            title_edit_->setText(title_);
        }
        overview_title_->setText(title_);

        update_title();
    }
    if (announcement_ != found->announcement)
    {
        auto const modified = announcement_edit_->toPlainText() != announcement_;
        announcement_ = found->announcement;
        if (!modified)
        {
            announcement_edit_->setPlainText(announcement_);
        }
        overview_announcement_->setText(announcement_);
        overview_announcement_->setVisible(!announcement_.isEmpty());
        announcement_heading_->setVisible(!announcement_.isEmpty());
        QTimer::singleShot(0, this, &group_dialog::update_announcement_preview);
    }
    pin_id_ = found->pinned_message.id;
    const bool has_pin = pin_id_ > cleared_through_;
    const auto preview = found->pinned_message.deleted ? QStringLiteral("消息已撤回") : found->pinned_message.text.simplified();
    overview_pin_->setText(QStringLiteral("置顶消息 · %1").arg(grapheme_prefix(preview, 200)).replace(QLatin1Char('&'), QStringLiteral("&&")));
    overview_pin_->setVisible(has_pin);
    approval_->setChecked(found->join_approval);
    group_muted_ = found->group_muted;
    server_clock_delta_ = found->server_clock_delta;
    refresh_speech();
    all_mute_->setChecked(group_muted_);
    update_actions();
}

void group_dialog::discard_history(qint64 conversation, qint64 through)
{
    if (conversation != conversation_)
    {
        return;
    }
    cleared_through_ = std::max(cleared_through_, through);
    if (pin_id_ <= cleared_through_)
    {
        overview_pin_->hide();
    }
}

void group_dialog::set_error(QString const& error)
{
    available_ = false;
    pending_ = false;
    toast_->show_message(error, toast_kind::kError);
    update_actions();
}

void group_dialog::set_invite(qint64 conversation, QString const& token, QString const& error)
{
    if (conversation != conversation_)
    {
        return;
    }
    auto const self = std::find_if(members_.begin(), members_.end(), [this](auto const& member) { return member.id == self_user_; });
    if (self == members_.end() || self->role == chat::member_role::kMember)
    {
        return;
    }
    if (!error.isEmpty())
    {
        copy_after_create_ = false;
        toast_->show_message(error, toast_kind::kError);
        return;
    }
    invite_edit_->setText(token.isEmpty() ? QString{} : QString::fromStdString(chat::format_invite_token(token.toStdString())));
    invite_edit_->setCursorPosition(0);
    if (std::exchange(copy_after_create_, false) && !token.isEmpty())
    {
        QGuiApplication::clipboard()->setText(invite_edit_->text());
        toast_->show_message(QStringLiteral("邀请码已复制"), toast_kind::kInfo);
    }
    update_actions();
}

void group_dialog::set_requests(qint64 conversation, QList<pending_request> requests, qint64 next, bool older, QString const& error)
{
    if (conversation != conversation_)
    {
        return;
    }
    if (!error.isEmpty())
    {
        requests_->set_error(conversation, error);
    }
    else
    {
        requests_->set_requests(conversation, requests, next, older);
    }
    update_request_count(next > 0);
}

void group_dialog::finish_response(qint64 conversation, qint64 user, bool accept, QString const& error)
{
    if (conversation != conversation_)
    {
        return;
    }
    requests_->finish_response(conversation, user, accept, error.isEmpty());
    if (!error.isEmpty())
    {
        toast_->show_message(error, toast_kind::kError);
    }
    update_request_count(false);
}

void group_dialog::update_request_count(bool more)
{
    auto const count = requests_->pending_count(conversation_);
    requests_button_->setText(count ? QStringLiteral("入群申请 (%1%2)").arg(count).arg(more ? QStringLiteral("+") : QString{})
                                    : QStringLiteral("入群申请"));
}

void group_dialog::refresh_requests()
{
    requests_->begin_loading(conversation_);
    client_.get_group_join_requests(conversation_, 0);
}

void group_dialog::refresh_member_status() { refresh_speech(); }

void group_dialog::refresh_speech()
{
    auto const now = QDateTime::currentMSecsSinceEpoch() + server_clock_delta_;
    auto next = std::numeric_limits<qint64>::max();
    for (int row = 0; row < list_->count(); ++row)
    {
        auto const& member = members_[row];
        auto const role = member.role == chat::member_role::kOwner   ? QStringLiteral("群主")
                          : member.role == chat::member_role::kAdmin ? QStringLiteral("管理员")
                                                                     : QString{};
        auto badge = role;
        if (member.id == self_user_)
        {
            badge += badge.isEmpty() ? QStringLiteral("你") : QStringLiteral(" · 你");
        }
        QString description;
        if (member.role == chat::member_role::kMember)
        {
            if (member.speech_until == -1)
            {
                description = QStringLiteral("永久禁言");
            }
            else if (member.speech_until > now)
            {
                next = std::min(next, member.speech_until);
                description =
                    QStringLiteral("禁言至 %1").arg(QDateTime::fromMSecsSinceEpoch(member.speech_until).toString(QStringLiteral("MM-dd HH:mm:ss")));
            }
        }
        auto const presence = chat_.member_presence(member.id);
        if (presence)
        {
            auto const label = presence_text(presence->online);
            if (!label.isEmpty())
            {
                description = description.isEmpty() ? label : label + QStringLiteral(" · ") + description;
            }
        }
        auto* item = list_->item(row);
        item->setData(user_model::kOnlineRole, presence && presence->online);
        item->setData(user_delegate::kBadgeRole, badge);
        item->setStatusTip(description);
        const auto accessible = item->text() + (badge.isEmpty() ? QString{} : QStringLiteral(" · ") + badge) +
                                (description.isEmpty() ? QString{} : QStringLiteral(" · ") + description);
        item->setData(Qt::AccessibleTextRole, accessible);
    }
    if (next == std::numeric_limits<qint64>::max())
    {
        speech_expiry_->stop();
    }
    else
    {
        speech_expiry_->start(static_cast<int>(std::min<qint64>(next - now, std::numeric_limits<int>::max())));
    }
}

void group_dialog::begin_action()
{
    pending_ = true;
    update_actions();
}

void group_dialog::update_actions()
{
    auto const self = std::find_if(members_.begin(), members_.end(), [this](auto const& member) { return member.id == self_user_; });
    auto const owner = self != members_.end() && self->role == chat::member_role::kOwner;
    auto const manager = self != members_.end() && self->role != chat::member_role::kMember;
    auto const can_manage = available_ && manager;
    auto const enabled = available_ && !pending_;
    all_mute_->setEnabled(enabled && manager);
    dissolve_button_->setVisible(owner);
    dissolve_button_->setEnabled(enabled && owner);
    invite_controls_->setVisible(manager);
    approval_->setEnabled(enabled && manager);
    management_button_->setVisible(can_manage);
    requests_button_->setVisible(can_manage);
    notification_->setEnabled(enabled && self != members_.end());
    if (!manager)
    {
        invite_edit_->clear();
        copy_after_create_ = false;
    }
    auto const has_invite = !invite_edit_->text().isEmpty();
    overview_invite_->setVisible(manager && has_invite);
    overview_invite_->setText(QStringLiteral("邀请码 · ") + invite_edit_->text());
    overview_copy_invite_->setVisible(manager);
    overview_copy_invite_->setText(has_invite ? QStringLiteral("复制邀请码") : QStringLiteral("生成并复制邀请码"));
    overview_copy_invite_->setEnabled(enabled && manager);
    if (!can_manage)
    {
        if (pages_->currentWidget() == management_scroll_ || pages_->currentWidget() == requests_ || pages_->currentWidget() == governance_)
        {
            show_page(overview_scroll_);
        }
    }
    requests_->set_connection_available(available_);
    create_invite_button_->setVisible(!has_invite);
    copy_invite_button_->setVisible(has_invite);
    revoke_invite_button_->setVisible(has_invite);
    for (auto* button : {create_invite_button_, copy_invite_button_, revoke_invite_button_})
    {
        button->setEnabled(enabled && manager);
    }
    edit_description_->setEnabled(enabled && manager);
    change_avatar_->setEnabled(enabled && manager);
    clear_avatar_->setVisible(manager && avatars_ && avatars_->state(-conversation_).present);
    clear_avatar_->setEnabled(enabled);
    title_edit_->setEnabled(enabled && manager);
    if (!manager && announcement_edit_->toPlainText() != announcement_)
    {
        announcement_edit_->setPlainText(announcement_);
    }
    announcement_edit_->setReadOnly(!enabled || !manager);
    auto const announcement = announcement_edit_->toPlainText();
    auto const announcement_bytes = announcement.toUtf8();
    auto const announcement_value = chat::text_is_blank(announcement_bytes.toStdString()) ? QString{} : announcement;
    announcement_button_->setEnabled(enabled && manager && announcement_value != announcement_ &&
                                     static_cast<std::size_t>(announcement_bytes.size()) <= chat::kMaxGroupNoticeBytes &&
                                     !announcement.contains(QChar{}));
    announcement_button_->setToolTip(static_cast<std::size_t>(announcement.toUtf8().size()) > chat::kMaxGroupNoticeBytes
                                         ? QStringLiteral("公告超过 %1 KiB，请缩短后保存。").arg(chat::kMaxGroupNoticeBytes / 1024)
                                         : QString{});
    clear_announcement_button_->setVisible(!announcement_.isEmpty());
    clear_announcement_button_->setEnabled(enabled && manager);
    rename_button_->setEnabled(enabled && manager && chat::valid_group_title(title_edit_->text().toUtf8().toStdString()) &&
                               title_edit_->text() != title_);
    details_->setVisible(!description_->text().isEmpty() || !announcement_.isEmpty() || !overview_pin_->isHidden() ||
                         !overview_copy_invite_->isHidden());
    invite_button_->setVisible(can_manage);
    invite_button_->setEnabled(enabled && contacts_ready_);
    leave_button_->setEnabled(enabled && self != members_.end() && !owner);
    leave_button_->setVisible(self != members_.end() && !owner);
    leave_button_->setToolTip(owner ? QStringLiteral("请先将群主转让给一位管理员，再退出群聊。") : QString{});
    auto const admins = std::count_if(members_.begin(), members_.end(), [](auto const& member) { return member.role == chat::member_role::kAdmin; });
    auto const row = list_->currentRow();
    auto const selected = row >= 0 && row < members_.size();
    auto const admin = selected && members_[row].role == chat::member_role::kAdmin;
    admin_button_->setText(admin ? QStringLiteral("取消管理员") : QStringLiteral("设为管理员"));
    admin_button_->setEnabled(available_ && !pending_ && owner && selected && members_[row].role != chat::member_role::kOwner &&
                              (admin || admins < 3));
    transfer_button_->setEnabled(enabled && owner && selected && admin);
    member_mute_button_->setEnabled(enabled && manager && selected && members_[row].role == chat::member_role::kMember);
    ban_button_->setEnabled(member_mute_button_->isEnabled());
    remove_button_->setEnabled(enabled && manager && selected && members_[row].id != self_user_ && members_[row].role != chat::member_role::kOwner &&
                               (owner || !admin));
    for (int index = 0; index < list_->count() && index < members_.size(); ++index)
    {
        auto const& member = members_[index];
        list_->item(index)->setData(user_delegate::kMenuRole,
                                    manager && member.id != self_user_ && (owner || member.role == chat::member_role::kMember));
    }
}
