#include <QAction>
#include <QClipboard>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QMenu>
#include <QStyleOptionViewItem>
#include <QUrl>

#include <chat/reaction.hpp>

#include "chat_widget.hpp"
#include "conversation_model.hpp"
#include "download_tasks.hpp"
#include "icons.hpp"
#include "message_card.hpp"
#include "message_composer.hpp"
#include "message_delegate.hpp"
#include "message_list_view.hpp"
#include "message_model.hpp"
#include "message_selection_bar.hpp"
#include "outgoing_queue.hpp"
#include "reading_navigator.hpp"
#include "theme.hpp"
#include "theme_manager.hpp"

namespace
{
QAction* menu_action(QMenu& menu, QStringView icon, QString const& text, char const* color = "text_secondary")
{
    return menu.addAction(svg_icon(icon, themed(color)), text);
}
}

class chat_widget::message_menu
{
   public:
    message_menu(chat_widget& owner, QModelIndex const& index, QPoint position);
    void exec();

   private:
    bool valid() const;
    QUrl link_under_cursor(QPersistentModelIndex const& target) const;
    QString code_under_cursor(QPersistentModelIndex const& target) const;
    void copy_text(QAction* selected) const;
    void add_reply_and_copy();
    void add_reactions();
    void add_content_actions();
    void add_poll_actions();
    void add_management_actions();
    void close_when_target_changes();
    bool can_write_poll() const;
    bool can_close_poll() const;
    bool voted() const;
    bool handle_content(QAction* selected);
    bool handle_poll(QAction* selected);
    bool handle_management(QAction* selected);

    chat_widget& owner_;
    QMenu menu_;
    QPersistentModelIndex target_;
    QPoint position_;
    qint64 conversation_;
    qint64 message_id_;
    quint64 visit_;
    bool ordinary_;
    bool unpin_ = false;
    QString filename_;
    QString code_;
    QUrl url_;
    QVariant poll_;
    message_delegate* delegate_;
    QAction* reply_ = nullptr;
    QAction* copy_ = nullptr;
    QAction* copy_selection_ = nullptr;
    QAction* forward_ = nullptr;
    QAction* locate_reply_ = nullptr;
    QAction* copy_code_ = nullptr;
    QAction* open_link_ = nullptr;
    QAction* copy_link_ = nullptr;
    QAction* download_ = nullptr;
    QAction* preview_ = nullptr;
    QAction* retract_vote_ = nullptr;
    QAction* close_poll_ = nullptr;
    QAction* details_ = nullptr;
    QAction* bookmark_ = nullptr;
    QAction* group_pin_ = nullptr;
    QAction* multi_ = nullptr;
    QAction* readers_ = nullptr;
    QAction* edit_ = nullptr;
    QAction* remove_ = nullptr;
};

chat_widget::message_menu::message_menu(chat_widget& owner, QModelIndex const& index, QPoint position)
    : owner_(owner),
      menu_(&owner),
      target_(index),
      position_(position),
      conversation_(owner.active_conversation_),
      message_id_(index.data(message_model::kIdRole).toLongLong()),
      visit_(owner.conversation_visit_),
      ordinary_(index.data(message_model::kContentRole).toString() == QStringLiteral("message")),
      filename_(index.data(message_model::kAttachmentNameRole).toString()),
      poll_(index.data(message_model::kPollRole)),
      delegate_(static_cast<message_delegate*>(owner.messages_view_->itemDelegate()))
{
    owner_.reading_->resume_after_menu(menu_);
    style_menu_icons(menu_, chat_theme::kMenuIconSize);
    url_ = link_under_cursor(target_);
    code_ = code_under_cursor(target_);
}

bool chat_widget::message_menu::valid() const
{
    return visit_ == owner_.conversation_visit_ && conversation_ == owner_.active_conversation_ &&
           message_id_ > owner_.history_floor(conversation_) && target_.isValid() && !target_.data(message_model::kDeletedRole).toBool();
}

QUrl chat_widget::message_menu::link_under_cursor(QPersistentModelIndex const& target) const
{
    QStyleOptionViewItem option;
    option.initFrom(owner_.messages_view_);
    option.font = owner_.messages_view_->font();
    option.rect = owner_.messages_view_->visualRect(target);
    return message_delegate::link_at(option, target, position_);
}

QString chat_widget::message_menu::code_under_cursor(QPersistentModelIndex const& target) const
{
    QStyleOptionViewItem option;
    option.initFrom(owner_.messages_view_);
    option.font = owner_.messages_view_->font();
    option.rect = owner_.messages_view_->visualRect(target);
    return message_delegate::code_at(option, target, position_);
}

void chat_widget::message_menu::copy_text(QAction* selected) const
{
    auto const text =
        selected == copy_selection_ ? delegate_->selected_text(target_, *owner_.messages_view_) : target_.data(message_model::kTextRole).toString();
    if (!text.isEmpty())
    {
        QGuiApplication::clipboard()->setText(text);
    }
}

void chat_widget::message_menu::add_reply_and_copy()
{
    if (owner_.can_send())
    {
        reply_ = menu_action(menu_, u"reply", QStringLiteral("回复"));
    }
    if (!target_.data(message_model::kTextRole).toString().isEmpty())
    {
        copy_ = menu_action(menu_, u"copy", QStringLiteral("复制"));
    }
    if (!delegate_->selected_text(target_, *owner_.messages_view_).isEmpty())
    {
        copy_selection_ = menu_action(menu_, u"copy", QStringLiteral("复制选中文字"));
    }
}

void chat_widget::message_menu::add_reactions()
{
    if (ordinary_)
    {
        forward_ = menu_action(menu_, u"forward", QStringLiteral("转发"));
    }
    auto const own_reaction = target_.data(message_model::kOwnReactionRole).toString();
    if (!owner_.can_send())
    {
        if (!own_reaction.isEmpty())
        {
            menu_.addAction(QStringLiteral("取消表情回应"),
                            [this]
                            {
                                if (owner_.connection_available_ && valid())
                                {
                                    emit owner_.reaction_requested(conversation_, message_id_, {});
                                }
                            });
        }
        return;
    }
    auto* picker = menu_.addMenu(svg_icon(u"emoji", themed("text_secondary")), QStringLiteral("表情回应"));
    for (auto emoji : chat::kReactionChoices)
    {
        auto const text = QString::fromUtf8(emoji.data(), static_cast<qsizetype>(emoji.size()));
        auto* action = picker->addAction(text);
        action->setCheckable(true);
        action->setChecked(text == own_reaction);
        connect(action,
                &QAction::triggered,
                &menu_,
                [this, text]
                {
                    if (owner_.can_send() && valid())
                    {
                        emit owner_.reaction_requested(
                            conversation_, message_id_, text == target_.data(message_model::kOwnReactionRole).toString() ? QString{} : text);
                    }
                });
    }
}

void chat_widget::message_menu::add_content_actions()
{
    if (target_.data(message_model::kReplyTargetRole).toLongLong() > 0)
    {
        locate_reply_ = menu_action(menu_, u"reply", QStringLiteral("查看被回复的消息"));
    }
    if (!code_.isEmpty())
    {
        copy_code_ = menu_action(menu_, u"copy", QStringLiteral("复制代码"));
    }
    if (!url_.isEmpty())
    {
        open_link_ = menu_action(menu_, u"link", QStringLiteral("打开链接"));
        copy_link_ = menu_action(menu_, u"copy", QStringLiteral("复制链接"));
    }
    if (!filename_.isEmpty())
    {
        download_ = menu_action(menu_, u"download", QStringLiteral("下载文件"));
        if (owner_.downloads_)
        {
            owner_.downloads_->add_actions(menu_, {conversation_, message_id_});
        }
    }
    if (target_.data(message_model::kAttachmentTypeRole).toString().startsWith(QStringLiteral("image/")))
    {
        preview_ = menu_action(menu_, u"image", QStringLiteral("查看图片"));
    }
}

bool chat_widget::message_menu::can_write_poll() const
{
    return owner_.connection_available_ && valid() && poll_.isValid() && !target_.data(message_model::kPollRole).value<chat::poll_summary>().closed &&
           !target_.data(message_model::kPollPendingRole).toBool();
}

bool chat_widget::message_menu::can_close_poll() const
{
    auto const room = owner_.conversation(conversation_);
    return target_.data(message_model::kOutgoingRole).toBool() || (room && room->speech_role != chat::member_role::kMember);
}

bool chat_widget::message_menu::voted() const { return target_.data(message_model::kPollRole).value<chat::poll_summary>().selection != 0; }

void chat_widget::message_menu::add_poll_actions()
{
    if (poll_.isValid())
    {
        retract_vote_ = menu_action(menu_, u"back", QStringLiteral("撤回投票"));
        close_poll_ = menu_action(menu_, u"poll", QStringLiteral("结束投票"));
    }
    if (!ordinary_)
    {
        details_ = menu_.addAction(target_.data(message_model::kContentRole).toString() == QStringLiteral("poll") ? QStringLiteral("查看结果")
                                                                                                                  : QStringLiteral("查看聊天记录"));
    }
    if (!poll_.isValid())
    {
        return;
    }
    auto refresh = [this]
    {
        auto const current = target_.data(message_model::kPollRole).value<chat::poll_summary>();
        details_->setVisible(has_poll_results(current));
        retract_vote_->setVisible(can_write_poll() && voted() && !current.quiz);
        close_poll_->setVisible(can_write_poll() && can_close_poll());
    };
    refresh();
    connect(owner_.conversations_, &QAbstractItemModel::modelReset, &menu_, refresh);
    connect(owner_.messages_, &QAbstractItemModel::dataChanged, &menu_, refresh);
}

void chat_widget::message_menu::add_management_actions()
{
    bookmark_ = menu_action(menu_, u"bookmark", QStringLiteral("正在查询收藏状态…"));
    bookmark_->setEnabled(false);
    emit owner_.bookmark_menu_requested(message_id_, bookmark_);
    auto const current = owner_.conversation(owner_.active_conversation_);
    unpin_ = current && current->pinned_message.id == message_id_;
    if (owner_.messages_->can_manage_group())
    {
        group_pin_ = menu_action(menu_, u"pin", unpin_ ? QStringLiteral("取消置顶消息") : QStringLiteral("置顶消息"));
    }
    multi_ = menu_action(menu_, u"select", QStringLiteral("选择消息"));
    if (target_.data(message_model::kReadMembersRole).isValid())
    {
        readers_ = menu_action(menu_, u"contacts", QStringLiteral("已读成员"));
    }
    menu_.addSeparator();
    auto const own = target_.data(message_model::kOutgoingRole).toBool();
    if (ordinary_ && owner_.can_send() && filename_.isEmpty() && target_.data(message_model::kForwardedFromRole).toString().isEmpty() && own)
    {
        edit_ = menu_action(menu_, u"edit", QStringLiteral("编辑"));
    }
    if (own)
    {
        remove_ = menu_action(menu_, u"trash", QStringLiteral("撤回消息"), "danger");
    }
}

void chat_widget::message_menu::close_when_target_changes()
{
    connect(&owner_,
            &chat_widget::history_discarded,
            &menu_,
            [this](qint64 id, qint64 through)
            {
                if (id == conversation_ && message_id_ <= through)
                {
                    menu_.close();
                }
            });
    auto close_invalid = [this]
    {
        if (!valid())
        {
            menu_.close();
        }
    };
    connect(owner_.messages_, &QAbstractItemModel::dataChanged, &menu_, close_invalid);
    connect(owner_.messages_, &QAbstractItemModel::rowsRemoved, &menu_, close_invalid);
    connect(owner_.messages_, &QAbstractItemModel::modelReset, &menu_, close_invalid);
}

bool chat_widget::message_menu::handle_content(QAction* selected)
{
    if (selected == locate_reply_)
    {
        auto const id = target_.data(message_model::kReplyTargetRole).toLongLong();
        if (owner_.connection_available_ && id > owner_.history_floor(conversation_))
        {
            owner_.reading_->jump_to(id);
        }
        return true;
    }
    if (copy_code_ && selected == copy_code_)
    {
        if (code_under_cursor(target_) == code_)
        {
            QGuiApplication::clipboard()->setText(code_);
        }
        return true;
    }
    if (selected && (selected == open_link_ || selected == copy_link_))
    {
        if (link_under_cursor(target_) == url_)
        {
            if (selected == open_link_)
            {
                QDesktopServices::openUrl(url_);
            }
            else
            {
                QGuiApplication::clipboard()->setText(url_.toString(QUrl::FullyEncoded));
            }
        }
        return true;
    }
    if (selected == copy_ || selected == copy_selection_)
    {
        copy_text(selected);
        return true;
    }
    return false;
}

bool chat_widget::message_menu::handle_poll(QAction* selected)
{
    if (selected == close_poll_ || selected == retract_vote_)
    {
        if (selected == close_poll_ &&
            (!can_write_poll() || !can_close_poll() ||
             !confirm_action(
                 &owner_, QStringLiteral("结束投票"), QStringLiteral("结束后将保留结果，成员无法继续投票或改票。"), QStringLiteral("结束投票"))))
        {
            return true;
        }
        if (can_write_poll() &&
            (selected == close_poll_ ? can_close_poll() : voted() && !target_.data(message_model::kPollRole).value<chat::poll_summary>().quiz))
        {
            owner_.messages_->set_poll_pending(message_id_, true);
            emit owner_.poll_write_requested(conversation_, message_id_, selected == close_poll_ ? -1 : 0);
        }
        return true;
    }
    if (details_ && selected == details_ &&
        (!poll_.isValid() || has_poll_results(target_.data(message_model::kPollRole).value<chat::poll_summary>())))
    {
        emit owner_.content_requested(conversation_, message_id_, target_.data(message_model::kContentRole).toString());
        return true;
    }
    return false;
}

bool chat_widget::message_menu::handle_management(QAction* selected)
{
    if (selected == bookmark_)
    {
        emit owner_.bookmark_requested(message_id_, !bookmark_->data().toBool());
    }
    else if (forward_ && selected == forward_)
    {
        owner_.choose_forward_target({target_});
    }
    else if (selected == multi_)
    {
        owner_.selection_->set_selecting(true);
        owner_.messages_view_->setCurrentIndex(target_);
        owner_.messages_view_->selectionModel()->select(target_, QItemSelectionModel::ClearAndSelect);
        owner_.messages_view_->setFocus();
    }
    else if (group_pin_ && selected == group_pin_)
    {
        if (auto const room = owner_.conversation(conversation_);
            room && owner_.messages_->can_manage_group() && (!unpin_ || room->pinned_message.id == message_id_))
        {
            emit owner_.group_message_pin_requested(conversation_, unpin_ ? std::nullopt : std::optional<qint64>(message_id_));
        }
    }
    else if (readers_ && selected == readers_)
    {
        owner_.show_read_details(conversation_, message_id_);
    }
    else if ((download_ && selected == download_) || (preview_ && selected == preview_))
    {
        emit owner_.attachment_open_requested(conversation_, message_id_, filename_, preview_ && selected == preview_);
    }
    else if (remove_ && selected == remove_)
    {
        if (confirm_action(
                &owner_, QStringLiteral("撤回消息"), QStringLiteral("撤回后，所有成员的聊天记录都将显示撤回提示。"), QStringLiteral("撤回消息")) &&
            owner_.connection_available_ && valid())
        {
            emit owner_.delete_message_requested(conversation_, message_id_);
        }
    }
    else if (edit_ && selected == edit_)
    {
        if (owner_.can_send())
        {
            owner_.edit_message(conversation_, target_);
        }
    }
    else if (reply_ && selected == reply_)
    {
        if (owner_.can_send())
        {
            owner_.composer_->reply_to(message_id_);
        }
    }
    else
    {
        return false;
    }
    return true;
}

void chat_widget::message_menu::exec()
{
    add_reply_and_copy();
    auto const global = owner_.messages_view_->viewport()->mapToGlobal(position_);
    if (!owner_.connection_available_)
    {
        if (!menu_.isEmpty())
        {
            auto* selected = menu_.exec(global);
            if (selected && valid() && (selected == copy_ || selected == copy_selection_))
            {
                copy_text(selected);
            }
        }
        return;
    }
    add_reactions();
    menu_.addSeparator();
    add_content_actions();
    add_poll_actions();
    menu_.addSeparator();
    add_management_actions();
    close_when_target_changes();
    auto* selected = menu_.exec(global);
    if (!selected || !valid() || handle_content(selected) || !owner_.connection_available_)
    {
        return;
    }
    if (!handle_poll(selected))
    {
        handle_management(selected);
    }
}

void chat_widget::show_message_menu(QPoint position)
{
    if (selection_->selecting())
    {
        QMenu menu(this);
        reading_->resume_after_menu(menu);
        selection_->add_actions(menu);
        menu.addSeparator();
        menu.addAction(QStringLiteral("取消选择"), this, [this] { selection_->set_selecting(false); });
        connect(messages_view_->selectionModel(), &QItemSelectionModel::selectionChanged, &menu, &QMenu::close);
        menu.exec(messages_view_->viewport()->mapToGlobal(position));
        return;
    }
    auto const index = messages_view_->indexAt(position);
    if (index.isValid() && index.data(message_model::kSendStateRole).toInt() != message_model::kSent)
    {
        show_outgoing_menu(index, position);
        return;
    }
    if (!index.isValid() || index.data(message_model::kDeletedRole).toBool())
    {
        return;
    }
    message_menu(*this, index, position).exec();
}

void chat_widget::show_outgoing_menu(QModelIndex const& index, QPoint position)
{
    auto const client_id = index.data(message_model::kClientIdRole).toLongLong();
    auto const failed = index.data(message_model::kSendStateRole).toInt() == message_model::kFailed;
    auto const* found = outgoing_->find(client_id);
    if (!found)
    {
        return;
    }
    auto const visit = conversation_visit_;
    QMenu menu(this);
    reading_->resume_after_menu(menu);
    auto* copy = menu.addAction(QStringLiteral("复制"));
    bool const attachment = !found->path.isEmpty();
    if (attachment)
    {
        add_upload_actions(menu, client_id, visit);
    }
    auto* retry = !attachment && failed && can_send() ? menu_action(menu, u"send", QStringLiteral("重新发送")) : nullptr;
    auto* discard = !attachment && (failed || found->waiting) ? menu_action(menu, u"trash", QStringLiteral("删除待发消息"), "danger") : nullptr;
    connect(messages_,
            &QAbstractItemModel::modelReset,
            &menu,
            [this, &menu, visit]
            {
                if (visit != conversation_visit_)
                {
                    menu.close();
                }
            });
    auto* selected = menu.exec(messages_view_->viewport()->mapToGlobal(position));
    auto const* item = outgoing_->find(client_id);
    if (!selected || !item || visit != conversation_visit_)
    {
        return;
    }
    if (selected == copy)
    {
        QGuiApplication::clipboard()->setText(item->filename.isEmpty() ? item->text : item->filename);
        return;
    }
    if (selected == discard && (item->failed || item->waiting))
    {
        emit pending_text_action_requested(client_id, true);
    }
    else if (selected == retry && item->failed && can_send())
    {
        emit pending_text_action_requested(client_id, false);
    }
}
