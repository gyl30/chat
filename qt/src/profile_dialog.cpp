#include "profile_dialog.hpp"

#include <algorithm>
#include <utility>

#include <QAbstractItemModel>
#include <QClipboard>
#include <QDialogButtonBox>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPushButton>
#include <QScrollArea>
#include <QToolButton>
#include <QVBoxLayout>

#include <chat/text.hpp>

#include "avatar.hpp"
#include "blocked_users.hpp"
#include "chat_widget.hpp"
#include "contacts_panel.hpp"
#include "conversation_model.hpp"
#include "icons.hpp"
#include "presence.hpp"
#include "profile_controls.hpp"
#include "profile_media.hpp"
#include "friend_action.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"
#include "toast.hpp"
#include "user_data.hpp"
#include "user_model.hpp"

profile_dialog::profile_dialog(chat_widget& chat, client_bridge* client, qint64 user, QString const& username, QWidget* parent)
    : QDialog(parent),
      chat_(chat),
      client_(client),
      avatars_(chat.avatars()),
      contacts_(&chat.contacts()),
      conversations_(&chat.rooms()),
      self_user_(chat.self_user())
{
    setObjectName(QStringLiteral("profileDialog"));
    setWindowTitle(username);
    setModal(true);
    resize(chat_theme::metrics().dialog.medium_width, 478);
    auto* layout = new QVBoxLayout(this);
    frame_dialog(*this);
    toast_ = new toast(*this);
    layout->setContentsMargins(chat_theme::metrics().profile.margins);
    layout->setSpacing(0);
    set_dialog_title(*findChild<QLabel*>(QStringLiteral("dialogTitle")), {});

    auto* scroll = new QScrollArea(this);
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto* content = new QWidget(scroll);
    content->setObjectName(QStringLiteral("profileContent"));
    auto* body = new QVBoxLayout(content);
    body->setContentsMargins(chat_theme::metrics().profile.body_margins);
    body->setSpacing(chat_theme::metrics().profile.body_spacing);
    scroll->setWidget(content);
    layout->addWidget(scroll, 1);

    auto* header = new QFrame(content);
    header->setObjectName(QStringLiteral("profileHeaderSection"));
    auto* header_layout = new QVBoxLayout(header);
    header_layout->setContentsMargins(chat_theme::metrics().profile.header_margins);
    header_layout->setSpacing(chat_theme::metrics().profile.header_spacing);

    auto* avatar = new QLabel(header);
    avatar->setObjectName(QStringLiteral("profileDialogAvatar"));
    avatar->setAlignment(Qt::AlignCenter);
    avatar->setFixedSize(chat_theme::metrics().profile.avatar, chat_theme::metrics().profile.avatar);
    avatar->setPixmap(avatar_icon(username, chat_theme::metrics().profile.avatar, avatars_.image(user)).pixmap(chat_theme::metrics().profile.avatar));
    connect(&avatars_,
            &avatar_cache::changed,
            this,
            [this, avatar, user, username](qint64 changed)
            {
                if (changed == user)
                {
                    avatar->setPixmap(avatar_icon(username, chat_theme::metrics().profile.avatar, avatars_.image(user))
                                          .pixmap(chat_theme::metrics().profile.avatar));
                }
            });
    header_layout->addWidget(avatar, 0, Qt::AlignHCenter);

    auto* name = new QLabel(username, header);
    name->setObjectName(QStringLiteral("profileDialogName"));
    name->setAlignment(Qt::AlignCenter);
    name->setTextFormat(Qt::PlainText);
    name->setWordWrap(true);
    name->setTextInteractionFlags(Qt::TextSelectableByMouse | Qt::TextSelectableByKeyboard);
    header_layout->addWidget(name);
    auto* relationship = new QLabel(header);
    relationship->setObjectName(QStringLiteral("profileRelationship"));
    relationship->setAlignment(Qt::AlignCenter);
    relationship->setWordWrap(true);
    header_layout->addWidget(relationship);

    auto* actions = new QHBoxLayout;
    actions->setSpacing(chat_theme::metrics().profile.actions_spacing);
    auto* message_button = profile_action(header, QStringLiteral("消息"), {});
    message_button->setObjectName(QStringLiteral("profileMessageButton"));
    auto* mute = profile_action(header, QStringLiteral("静音"), {});
    mute->setObjectName(QStringLiteral("profileMuteButton"));
    actions->addWidget(message_button, 1);
    actions->addWidget(mute, 1);
    header_layout->addLayout(actions);
    body->addWidget(header);

    auto* info = new QFrame(content);
    info->setObjectName(QStringLiteral("profileInfoSection"));
    auto* info_layout = new QVBoxLayout(info);
    info_layout->setContentsMargins(chat_theme::metrics().profile.info_margins);
    info_layout->setSpacing(chat_theme::metrics().profile.info_spacing);
    auto field = [info, info_layout](QString const& caption, QToolButton* accessory = nullptr)
    {
        auto* row = new QWidget(info);
        auto* line = new QHBoxLayout(row);
        line->setContentsMargins(0, 0, 0, 0);
        auto* labels = new QVBoxLayout;
        labels->setSpacing(chat_theme::metrics().profile.label_spacing);
        auto* value = new QLabel(row);
        value->setTextFormat(Qt::PlainText);
        value->setWordWrap(true);
        value->setTextInteractionFlags(Qt::TextSelectableByMouse);
        auto* label = new QLabel(caption, row);
        label->setObjectName(QStringLiteral("profileFieldCaption"));
        labels->addWidget(value);
        labels->addWidget(label);
        line->addLayout(labels, 1);
        if (accessory)
        {
            line->addWidget(accessory);
        }
        info_layout->addWidget(row);
        row->hide();
        return value;
    };
    auto* copy_username = new QToolButton(info);
    copy_username->setObjectName(QStringLiteral("profileCopyUsername"));
    copy_username->setProperty("navigationTool", true);
    copy_username->setAccessibleName(QStringLiteral("复制用户名"));
    copy_username->setToolTip(QStringLiteral("复制用户名"));
    copy_username->setIconSize(chat_theme::metrics().icon.action_size());
    copy_username->setFixedSize(chat_theme::metrics().profile.copy_button, chat_theme::metrics().profile.copy_button);
    auto copy_icon = [copy_username]
    { copy_username->setIcon(svg_icon(u"copy", themed("text_secondary"), chat_theme::metrics().icon.action_size())); };
    copy_icon();
    connect(&theme_manager::instance(), &theme_manager::changed, copy_username, copy_icon);
    auto* account = field(QStringLiteral("用户名"), copy_username);
    auto* nickname = field(QStringLiteral("昵称"));
    auto* remark = field(QStringLiteral("好友备注"));
    auto* signature = field(QStringLiteral("简介"));
    signature->setObjectName(QStringLiteral("profileSignatureText"));
    auto* edit_profile = profile_action(header, QStringLiteral("编辑资料"), u"settings");
    edit_profile->setObjectName(QStringLiteral("editUserProfile"));
    edit_profile->setVisible(user == self_user_);
    edit_profile->setEnabled(false);
    auto* avatar_action = profile_action(header, QStringLiteral("更换头像"), u"image");
    avatar_action->setObjectName(QStringLiteral("changeAvatarButton"));
    avatar_action->setVisible(user == self_user_);
    actions->addWidget(edit_profile, 1);
    actions->addWidget(avatar_action, 1);
    connect(&chat_,
            &chat_widget::profile_received,
            this,
            [this, body, user, account, name, nickname, remark, signature, edit_profile, first = true](
                qint64 id, QString login, QString nick, QString text) mutable
            {
                if (id != user)
                {
                    return;
                }
                const auto alias = contacts_->remark(id);
                name->setText(user_display_name(login, nick, alias));
                auto set_value = [](QLabel* field, QString const& value)
                {
                    field->setText(value);
                    field->parentWidget()->setVisible(!value.isEmpty());
                };
                set_value(account, login);
                set_value(nickname, nick == login || nick == name->text() ? QString{} : nick);
                set_value(remark, alias == login || alias == nick || alias == name->text() ? QString{} : alias);
                set_value(signature, text);
                edit_profile->setProperty("nickname", nick);
                edit_profile->setEnabled(chat_.connection_available());
                if (first)
                {
                    first = false;
                    body->layout()->activate();
                    resize(width(), std::clamp(body->sizeHint().height() + 48, 365, 620));
                }
            });
    connect(&contacts_->model(), &QAbstractItemModel::modelReset, this, [this, user] { emit profile_requested(user); });
    connect(copy_username, &QToolButton::clicked, this, [account] { QGuiApplication::clipboard()->setText(account->text()); });
    connect(edit_profile,
            &QToolButton::clicked,
            this,
            [this, edit_profile, signature]
            {
                QDialog editor(this);
                editor.setWindowTitle(QStringLiteral("编辑个人资料"));
                QVBoxLayout layout(&editor);
                frame_dialog(editor, false);
                QLineEdit nick(edit_profile->property("nickname").toString(), &editor);
                QLineEdit text(signature->text(), &editor);
                nick.setObjectName(QStringLiteral("profileNickname"));
                text.setObjectName(QStringLiteral("profileSignature"));
                layout.addWidget(new QLabel(QStringLiteral("昵称（最多 32 个字符）"), &editor));
                layout.addWidget(&nick);
                layout.addWidget(new QLabel(QStringLiteral("个性签名（最多 128 个字符）"), &editor));
                layout.addWidget(&text);
                QDialogButtonBox buttons(QDialogButtonBox::Save | QDialogButtonBox::Cancel, &editor);
                layout.addWidget(&buttons);
                connect(&buttons, &QDialogButtonBox::accepted, &editor, &QDialog::accept);
                connect(&buttons, &QDialogButtonBox::rejected, &editor, &QDialog::reject);
                auto* save = buttons.button(QDialogButtonBox::Save);
                auto validate = [&nick, save] { save->setEnabled(chat::valid_nickname(nick.text().toStdString())); };
                connect(&nick, &QLineEdit::textChanged, &editor, validate);
                validate();
                if (editor.exec() == QDialog::Accepted)
                {
                    emit profile_edit_requested(nick.text(), text.text());
                }
            });
    if (user != self_user_)
    {
        connect(&chat_,
                &chat_widget::profile_access_changed,
                this,
                [this, user, signature]
                {
                    signature->parentWidget()->hide();
                    emit profile_requested(user);
                });
    }
    setup_friendship(info_layout, relationship, message_button, user, username);

    auto* shared = client_ && user != self_user_ ? new profile_media(*client_, chat_, content) : nullptr;
    auto direct = [this, user]() -> std::optional<conversation_data>
    {
        auto const& rooms = conversations_->items();
        auto const found = std::ranges::find_if(rooms, [user](auto const& room) { return room.direct() && room.user == user; });
        return found != rooms.end() && contacts_->is_contact(user) ? std::optional{*found} : std::nullopt;
    };
    auto update_shared = [this, direct, mute, shared]
    {
        auto const room = direct();
        if (shared)
        {
            shared->set_conversation(room ? room->id : 0);
        }
        mute->setVisible(room.has_value());
        mute->setEnabled(chat_.connection_available());
        display_notification_action(*mute, room && room->muted());
    };
    connect(contacts_, &contacts_panel::changed, this, update_shared);
    connect(&chat_, &chat_widget::notification_expired, this, update_shared);
    connect(&theme_manager::instance(), &theme_manager::changed, this, update_shared);
    connect(conversations_, &QAbstractItemModel::modelReset, this, update_shared);
    connect(conversations_, &QAbstractItemModel::dataChanged, this, update_shared);
    connect(mute,
            &QToolButton::clicked,
            this,
            [this, direct]
            {
                if (auto const room = direct(); chat_.connection_available() && room)
                {
                    emit notification_level_requested(room->id, room->muted() ? chat::notification_level::kAll : chat::notification_level::kMuted, 0);
                }
            });
    update_shared();
    if (shared)
    {
        connect(shared,
                &profile_media::history_requested,
                this,
                [this, direct](int kind)
                {
                    if (auto const room = direct(); chat_.connection_available() && room)
                    {
                        emit chat_history_requested(room->id, room->display_name(), kind);
                    }
                });
    }
    if (user == self_user_)
    {
        setup_avatar(info_layout, avatar_action, user);
        auto* bookmarks = profile_entry(info, QStringLiteral("消息收藏"), u"bookmark");
        bookmarks->setObjectName(QStringLiteral("profileBookmarks"));
        info_layout->addWidget(bookmarks);
        connect(bookmarks, &QPushButton::clicked, this, [this] { emit profile_bookmarks_requested(this); });
        bookmarks->setEnabled(chat_.connection_available());
        connect(&chat_,
                &chat_widget::connection_availability_changed,
                bookmarks,
                [this, bookmarks] { bookmarks->setEnabled(chat_.connection_available()); });
    }
    body->addWidget(info);
    if (shared)
    {
        shared->layout()->setContentsMargins(chat_theme::metrics().profile.shared_margins);
        body->addWidget(shared);
    }
    if (auto* remove = findChild<QPushButton*>(QStringLiteral("removeContactButton")))
    {
        body->addWidget(remove);
    }
    if (user != self_user_)
    {
        body->addWidget(setup_block(content, user, username));
    }
    body->addStretch();

    setFocus(Qt::OtherFocusReason);
}

void profile_dialog::setup_friendship(
    QVBoxLayout* info_layout, QLabel* relationship, QToolButton* message_button, qint64 user, QString const& username)
{
    auto* info = info_layout->parentWidget();
    QPushButton* remove_contact_button = nullptr;
    if (user != self_user_)
    {
        auto* remove = profile_entry(info, QStringLiteral("删除好友"), u"user-minus", true);
        remove_contact_button = remove;
        remove->setObjectName(QStringLiteral("removeContactButton"));
        connect(remove,
                &QPushButton::clicked,
                this,
                [this, user, username]
                {
                    if (!confirm_contact_removal(this, username))
                    {
                        return;
                    }
                    accept();
                    emit contact_remove_requested(user);
                });
    }
    auto* header = relationship->parentWidget();
    auto* header_layout = static_cast<QVBoxLayout*>(header->layout());
    auto* decision = new QWidget(header);
    decision->setObjectName(QStringLiteral("profileRequestActions"));
    auto* decision_layout = new QHBoxLayout(decision);
    decision_layout->setContentsMargins(chat_theme::metrics().profile.decision_margins);
    decision_layout->setSpacing(chat_theme::metrics().profile.decision_spacing);
    auto request_button = [decision, decision_layout](QString const& text, QString const& name, bool primary)
    {
        auto* button = new QPushButton(text, decision);
        button->setObjectName(name);
        button->setProperty("requestButton", true);
        button->setProperty("primary", primary);
        button->setAutoDefault(false);
        button->setCursor(Qt::PointingHandCursor);
        button->setFixedHeight(chat_theme::metrics().control.button);
        button->setMinimumWidth(chat_theme::metrics().profile.decision_button_min_width);
        decision_layout->addWidget(button);
        return button;
    };
    decision_layout->addStretch();
    auto* reject_request = request_button(QStringLiteral("拒绝"), QStringLiteral("rejectFriendRequestButton"), false);
    auto* accept_request = request_button(QStringLiteral("接受"), QStringLiteral("acceptFriendRequestButton"), true);
    decision_layout->addStretch();
    header_layout->insertWidget(header_layout->indexOf(relationship) + 1, decision);
    auto tile_icon = [this, user, message_button]
    {
        message_button->setIcon(svg_icon(contacts_->is_contact(user) ? u"chat" : u"user-plus", themed("text_secondary"), message_button->iconSize()));
    };
    connect(&theme_manager::instance(), &theme_manager::changed, message_button, tile_icon);
    auto update_contact = [this, user, relationship, message_button, remove_contact_button, decision, reject_request, accept_request, tile_icon]
    {
        auto const state = contacts_->state(user);
        auto const incoming = state == chat::friendship_state::kIncomingPending;
        auto const outgoing = state == chat::friendship_state::kOutgoingPending;
        if (user == self_user_)
        {
            relationship->setText(QStringLiteral("我的账号"));
        }
        else if (state == chat::friendship_state::kAccepted)
        {
            auto const presence = chat_.member_presence(user).value_or(presence_data{});
            auto const text = presence_text(presence.online);
            relationship->setText(text.isEmpty() ? QStringLiteral("已是好友") : text);
        }
        else if (incoming)
        {
            relationship->clear();
        }
        else
        {
            relationship->setText(outgoing ? QStringLiteral("已发出申请，等待对方同意") : QStringLiteral("还不是好友"));
        }
        auto const pending = contacts_->action_pending(user);
        auto const available = chat_.connection_available() && !pending;
        message_button->setVisible(user != self_user_ && !incoming && !outgoing);
        message_button->setText(state == chat::friendship_state::kAccepted ? QStringLiteral("消息") : QStringLiteral("添加好友"));
        message_button->setEnabled(available);
        tile_icon();
        if (remove_contact_button)
        {
            remove_contact_button->setVisible(state == chat::friendship_state::kAccepted);
            remove_contact_button->setEnabled(chat_.connection_available());
        }
        relationship->setVisible(!incoming);
        decision->setVisible(user != self_user_ && incoming);
        for (auto* button : {reject_request, accept_request})
        {
            button->setEnabled(available);
        }
    };
    update_contact();
    connect(&contacts_->model(), &QAbstractItemModel::modelReset, this, update_contact);
    connect(&contacts_->model(), &QAbstractItemModel::dataChanged, this, update_contact);
    connect(contacts_, &contacts_panel::changed, this, update_contact);
    auto respond = [this, user, username, decision](friend_action action)
    {
        if (!chat_.connection_available() || contacts_->state(user) != chat::friendship_state::kIncomingPending)
        {
            return;
        }
        for (auto* button : decision->findChildren<QPushButton*>())
        {
            button->setEnabled(false);
        }
        close_on_success_ = action == friend_action::kReject;
        contacts_->request_action(user, username, action);
    };
    connect(reject_request, &QPushButton::clicked, this, [respond] { respond(friend_action::kReject); });
    connect(accept_request, &QPushButton::clicked, this, [respond] { respond(friend_action::kAccept); });
    connect(contacts_,
            &contacts_panel::action_finished,
            this,
            [this, user, update_contact](qint64 changed, QString error)
            {
                if (changed != user)
                {
                    return;
                }
                auto const close = std::exchange(close_on_success_, false);
                if (!error.isEmpty())
                {
                    toast_->show_message(error, toast_kind::kError);
                    update_contact();
                }
                else if (close)
                {
                    accept();
                }
            });
    connect(message_button,
            &QToolButton::clicked,
            this,
            [this, user, username, message_button]
            {
                if (!chat_.connection_available() || user == self_user_)
                {
                    return;
                }
                if (contacts_->is_contact(user))
                {
                    accept();
                    emit chat_requested(user, username);
                }
                else if (contacts_->state(user) == chat::friendship_state::kNone)
                {
                    message_button->setEnabled(false);
                    close_on_success_ = true;
                    contacts_->request_action(user, username, friend_action::kAdd);
                }
            });
}

void profile_dialog::setup_avatar(QVBoxLayout* info_layout, QToolButton* change, qint64 user)
{
    auto* info = info_layout->parentWidget();
    auto* remove = new QPushButton(QStringLiteral("移除头像"), info);
    remove->setObjectName(QStringLiteral("removeAvatarButton"));
    auto* status = new QLabel(info);
    status->setObjectName(QStringLiteral("avatarUploadStatus"));
    status->setWordWrap(true);
    info_layout->addWidget(remove);
    info_layout->addWidget(status);
    auto update = [this, user, change, remove, status]
    {
        change->setEnabled(chat_.connection_available() && !chat_.avatar_updating());
        auto const present = avatars_.state(user).present;
        remove->setVisible(present);
        remove->setEnabled(chat_.connection_available() && !chat_.avatar_updating() && present);
        if (chat_.avatar_updating())
        {
            status->setText(QStringLiteral("正在更新头像…"));
        }
        status->setVisible(!status->text().isEmpty());
    };
    update();
    connect(&avatars_, &avatar_cache::changed, this, [update](qint64) { update(); });
    connect(&chat_,
            &chat_widget::avatar_update_finished,
            this,
            [status, update](QString error)
            {
                status->setText(error);
                update();
            });
    connect(change,
            &QToolButton::clicked,
            this,
            [this, status, update]
            {
                auto bytes = choose_avatar(this);
                if (!bytes)
                {
                    status->setText(bytes.error());
                    status->show();
                    return;
                }
                if (bytes->isEmpty())
                {
                    return;
                }
                chat_.set_avatar(std::move(*bytes));
                update();
            });
    connect(remove,
            &QPushButton::clicked,
            this,
            [this, update]
            {
                chat_.clear_avatar();
                update();
            });
}

QPushButton* profile_dialog::setup_block(QWidget* parent, qint64 user, QString const& username)
{
    auto& blocks = chat_.blocks();
    auto* button = profile_entry(parent, QStringLiteral("拉黑"), u"ban", true);
    button->setObjectName(QStringLiteral("blockUserButton"));
    auto update = [this, &blocks, button, user]
    {
        auto const blocked = blocks.contains(user);
        button->setText(blocked ? QStringLiteral("取消拉黑") : QStringLiteral("拉黑"));
        button->setAccessibleName(button->text());
        button->setProperty("blocked", blocked);
        button->setEnabled(chat_.connection_available() && blocks.loaded() && !blocks.pending(user));
    };
    update();
    connect(&blocks, &blocked_users::changed, button, update);
    connect(&chat_, &chat_widget::connection_availability_changed, button, update);
    connect(&blocks,
            &blocked_users::action_finished,
            this,
            [this, user](qint64 changed, bool blocked, QString const& error)
            {
                if (changed != user)
                {
                    return;
                }
                if (!error.isEmpty())
                {
                    toast_->show_message(QStringLiteral("%1失败：%2").arg(blocked ? QStringLiteral("拉黑") : QStringLiteral("取消拉黑"), error),
                                         toast_kind::kError);
                }
            });
    connect(button,
            &QPushButton::clicked,
            this,
            [this, &blocks, user, username]
            {
                if (!chat_.connection_available() || blocks.pending(user))
                {
                    return;
                }
                auto const blocked = blocks.contains(user);
                if (!blocked && !confirm_user_block(this, username))
                {
                    return;
                }
                blocks.request(user, !blocked);
            });
    return button;
}
