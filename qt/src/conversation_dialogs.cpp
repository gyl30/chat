#include "conversation_dialogs.hpp"

#include <ranges>
#include <utility>

#include <QApplication>
#include <QDialog>
#include <QPixmap>
#include <QWidget>

#include "attachment_dialog.hpp"
#include "chat_history_dialog.hpp"
#include "chat_widget.hpp"
#include "client_bridge.hpp"
#include "download_tasks.hpp"
#include "group_dialog.hpp"
#include "message_search_dialog.hpp"
#include "reading_navigator.hpp"

namespace
{

void close_with_children(QDialog& dialog)
{
    auto const children = dialog.findChildren<QDialog*>();
    for (auto* child : children | std::views::reverse)
    {
        child->done(QDialog::Rejected);
    }
    dialog.done(QDialog::Rejected);
}

}

conversation_dialogs::conversation_dialogs(client_bridge& client, chat_widget& chat, QWidget& host, std::function<bool()> online)
    : QObject(&host), client_(client), chat_(chat), host_(host), online_(std::move(online))
{
}

void conversation_dialogs::show_group_details(qint64 conversation, qint64 self_user, QString const& title, bool requests)
{
    auto const snapshot = chat_.conversation(conversation);
    if (!snapshot || !snapshot->group)
    {
        return;
    }
    group_dialog dialog(client_, conversation, self_user, title, snapshot->announcement, snapshot->join_approval, &host_, chat_);
    dialog.open_requests_on_load(requests);
    dialog.discard_history(conversation, chat_.history_floor(conversation));
    dialog.set_conversations({*snapshot}, {});
    connect(&dialog,
            &group_dialog::history_requested,
            &dialog,
            [this, conversation](int category)
            {
                if (auto const current = chat_.conversation(conversation))
                {
                    show_chat_history(conversation, current->username, category);
                }
            });
    connect(&dialog,
            &group_dialog::pinned_requested,
            &dialog,
            [this, conversation, &dialog](qint64 message)
            {
                dialog.accept();
                chat_.locate_message(conversation, message);
            });
    connect(&dialog,
            &group_dialog::notification_requested,
            &client_,
            [this, conversation](bool mute)
            { client_.set_notification_level(conversation, mute ? chat::notification_level::kMuted : chat::notification_level::kAll, 0); });
    connect(&client_,
            &client_bridge::notifications_changed,
            &dialog,
            [&dialog, conversation](qint64 id)
            {
                if (id == conversation)
                {
                    dialog.refresh_notifications();
                }
            });
    connect(&chat_, &chat_widget::history_discarded, &dialog, &group_dialog::discard_history);
    connect(&dialog,
            &group_dialog::user_requested,
            &chat_,
            [this, &dialog](qint64 user, QString const& name) { chat_.show_user_details(user, name, &dialog); });
    connect(&chat_, &chat_widget::direct_conversation_requested, &dialog, [&dialog] { close_with_children(dialog); });
    connect(&client_, &client_bridge::presences_received, &dialog, &group_dialog::refresh_member_status);
    connect(&client_, &client_bridge::presence_changed, &dialog, &group_dialog::refresh_member_status);
    connect(&client_, &client_bridge::profile_changed, &dialog, [this, conversation] { client_.get_members(conversation); });
    connect(&client_, &client_bridge::members_received, &dialog, &group_dialog::set_members);
    connect(&client_, &client_bridge::group_action_finished, &dialog, &group_dialog::finish_action);
    connect(&client_, &client_bridge::group_invite_received, &dialog, &group_dialog::set_invite);
    connect(&client_, &client_bridge::group_join_requests_received, &dialog, &group_dialog::set_requests);
    connect(&dialog,
            &group_dialog::approval_requested,
            &dialog,
            [this, conversation](bool required) { client_.set_group_join_approval(conversation, required); });
    connect(&dialog,
            &group_dialog::requests_requested,
            &dialog,
            [this, conversation](qint64 before) { client_.get_group_join_requests(conversation, before); });
    connect(&dialog,
            &group_dialog::request_response_requested,
            &dialog,
            [this, conversation](qint64 user, bool accept) { client_.respond_group_join_request(conversation, user, accept); });
    connect(&client_, &client_bridge::group_join_response_finished, &dialog, &group_dialog::finish_response);
    connect(&client_,
            &client_bridge::group_join_request_changed,
            &dialog,
            [&dialog, conversation](qint64 id, qint64, chat::group_join_request_state)
            {
                if (id == conversation)
                {
                    dialog.refresh_requests();
                }
            });
    connect(&dialog,
            &group_dialog::invite_link_requested,
            &dialog,
            [this, conversation](std::optional<bool> create) { client_.group_invite(conversation, create); });
    connect(
        &client_,
        &client_bridge::disconnected,
        &dialog,
        [&dialog] { dialog.set_error(QStringLiteral("连接已断开，请重连后重新打开群成员。")); },
        Qt::AutoConnection);
    connect(&dialog,
            &group_dialog::admin_requested,
            this,
            [this, conversation](qint64 user, bool admin) { client_.set_group_admin(conversation, user, admin); });
    connect(
        &dialog, &group_dialog::transfer_requested, this, [this, conversation](qint64 user) { client_.transfer_group_owner(conversation, user); });
    connect(&dialog, &group_dialog::remove_requested, this, [this, conversation](qint64 user) { client_.remove_group_member(conversation, user); });
    connect(&client_,
            &client_bridge::conversation_changed,
            &dialog,
            [&dialog, conversation](qint64 id, bool removed)
            {
                if (removed && id == conversation)
                {
                    close_with_children(dialog);
                }
            });
    connect(&client_, &client_bridge::contacts_received, &dialog, &group_dialog::set_contacts, Qt::AutoConnection);
    connect(&client_, &client_bridge::conversations_received, &dialog, &group_dialog::set_conversations, Qt::AutoConnection);
    connect(&dialog,
            &group_dialog::rename_requested,
            this,
            [this, conversation](QString title) { client_.rename_group(conversation, std::move(title)); });
    connect(&dialog,
            &group_dialog::description_requested,
            this,
            [this, conversation](QString text) { client_.set_group_description(conversation, std::move(text)); });
    connect(&dialog,
            &group_dialog::group_avatar_requested,
            this,
            [this, conversation](QByteArray data) { client_.set_group_avatar(conversation, std::move(data)); });
    connect(&dialog,
            &group_dialog::announcement_requested,
            this,
            [this, conversation](QString text) { client_.set_group_announcement(conversation, std::move(text)); });
    connect(&dialog,
            &group_dialog::invite_requested,
            this,
            [this, conversation](QList<qint64> members) { client_.invite_group_members(conversation, std::move(members)); });
    connect(&dialog, &group_dialog::leave_requested, this, [this, conversation] { client_.leave_group(conversation); });
    connect(&dialog, &group_dialog::group_mute_requested, this, [this, conversation](bool muted) { client_.set_group_mute(conversation, muted); });
    connect(&dialog,
            &group_dialog::member_mute_requested,
            this,
            [this, conversation](qint64 user, qint64 seconds) { client_.set_group_member_mute(conversation, user, seconds); });
    connect(&dialog, &group_dialog::dissolve_requested, this, [this, conversation] { client_.dissolve_group(conversation); });
    client_.get_contacts();
    client_.get_friend_requests();
    client_.get_members(conversation);
    dialog.exec();
}

void conversation_dialogs::show_message_search(qint64 conversation, qint64 self_user, bool group, QString const& title, QString const& query)
{
    message_search_dialog dialog(conversation, self_user, group, title, query, &host_, &chat_.avatars());
    connect(&chat_,
            &chat_widget::history_discarded,
            &dialog,
            [&dialog, conversation](qint64 id)
            {
                if (id == conversation)
                {
                    dialog.reject();
                }
            });
    connect(&client_, &client_bridge::disconnected, &dialog, &QDialog::reject);
    connect(&dialog,
            &message_search_dialog::search_requested,
            &dialog,
            [this, conversation, group](QString query, qint64 before)
            {
                if (group && before == 0)
                {
                    client_.get_members(conversation);
                }
                client_.search_messages(conversation, std::move(query), before);
            });
    connect(&client_, &client_bridge::message_search_received, &dialog, &message_search_dialog::set_results, Qt::AutoConnection);
    connect(&client_, &client_bridge::members_received, &dialog, &message_search_dialog::set_members);
    connect(&client_, &client_bridge::messages_read, &dialog, &message_search_dialog::set_read_message);
    connect(&client_, &client_bridge::poll_changed, &dialog, &message_search_dialog::update_poll);
    connect(&client_, &client_bridge::reaction_changed, &dialog, &message_search_dialog::set_reactions, Qt::AutoConnection);
    connect(&client_, &client_bridge::message_updated, &dialog, &message_search_dialog::update_message, Qt::AutoConnection);
    connect(&client_,
            &client_bridge::conversation_changed,
            &dialog,
            [&dialog, conversation](qint64 id, bool removed)
            {
                if (removed && id == conversation)
                {
                    dialog.reject();
                }
                else if (id == conversation)
                {
                    dialog.set_members(id, {}, {});
                }
            });
    qint64 located = 0;
    connect(&dialog,
            &message_search_dialog::message_activated,
            &dialog,
            [&dialog, &located](qint64 message)
            {
                located = message;
                dialog.accept();
            });
    if (dialog.exec() == QDialog::Accepted && located > 0 && chat_.active_conversation() == conversation)
    {
        chat_.reading().jump_to(located);
    }
}

void conversation_dialogs::show_attachment(qint64 conversation, qint64 message, QString filename, bool preview, QWidget* parent)
{
    if (message <= chat_.history_floor(conversation))
    {
        return;
    }
    attachment_dialog dialog(
        client_.downloads(), conversation, message, filename, preview, parent ? parent : &host_, preview ? chat_.images().image(message) : QPixmap{});
    connect(&client_, &client_bridge::attachment_received, &dialog, &attachment_dialog::download_finished, Qt::AutoConnection);
    connect(&chat_,
            &chat_widget::history_discarded,
            &dialog,
            [&dialog, conversation, message](qint64 id, qint64 through)
            {
                if (id == conversation && message <= through)
                {
                    dialog.reject();
                }
            });
    connect(&dialog,
            &attachment_dialog::save_requested,
            &client_,
            [this, filename = std::move(filename)](qint64 conv, qint64 message_id, QString path)
            { client_.get_attachment(conv, message_id, filename, std::move(path)); });
    connect(&client_, &client_bridge::message_image_received, &dialog, &attachment_dialog::set_data);
    connect(&client_,
            &client_bridge::conversation_changed,
            &dialog,
            [&dialog, conversation](qint64 id, bool removed)
            {
                if (removed && id == conversation)
                {
                    dialog.reject();
                }
            });
    connect(&client_, &client_bridge::disconnected, &dialog, &QDialog::reject);
    connect(
        &client_,
        &client_bridge::message_updated,
        &dialog,
        [&dialog, message](qint64, message_data value, QString const&)
        {
            if (value.id == message && value.deleted)
            {
                dialog.reject();
            }
        },
        Qt::AutoConnection);
    auto const bytes = chat_.images().bytes(message);
    if (!bytes.isEmpty())
    {
        dialog.set_data(conversation, message, bytes, {});
    }
    else if (preview)
    {
        client_.get_message_image(conversation, message);
    }
    dialog.exec();
}

void conversation_dialogs::show_chat_history(qint64 conversation, QString const& title, int category)
{
    chat_history_dialog dialog(conversation,
                               title,
                               QApplication::activeModalWidget() ? QApplication::activeModalWidget() : &host_,
                               &chat_.avatars(),
                               &chat_.images(),
                               &client_.downloads());
    connect(&chat_,
            &chat_widget::history_discarded,
            &dialog,
            [&dialog, conversation](qint64 id)
            {
                if (id == conversation)
                {
                    dialog.reject();
                }
            });
    connect(&client_, &client_bridge::disconnected, &dialog, &QDialog::reject);
    connect(&dialog,
            &chat_history_dialog::history_requested,
            &dialog,
            [this, conversation, &dialog](chat::message_category category, QString query, qint64 before)
            {
                if (online_())
                {
                    client_.get_history(conversation, category, std::move(query), before);
                }
                else
                {
                    dialog.interrupt_loading();
                }
            });
    connect(&client_, &client_bridge::disconnected, &dialog, &chat_history_dialog::interrupt_loading);
    connect(&client_, &client_bridge::history_received, &dialog, &chat_history_dialog::set_history);
    connect(&client_, &client_bridge::message_updated, &dialog, &chat_history_dialog::update_message);
    connect(&client_,
            &client_bridge::conversation_changed,
            &dialog,
            [&dialog, conversation](qint64 id, bool removed)
            {
                if (removed && id == conversation)
                {
                    dialog.reject();
                }
            });
    qint64 located = 0;
    connect(&dialog,
            &chat_history_dialog::message_activated,
            &dialog,
            [&dialog, &located](qint64 message)
            {
                located = message;
                dialog.accept();
            });
    connect(&dialog,
            &chat_history_dialog::image_requested,
            &dialog,
            [this, conversation, &dialog](qint64 message, QString filename)
            { show_attachment(conversation, message, std::move(filename), true, &dialog); });
    dialog.start(static_cast<chat::message_category>(category));
    if (dialog.exec() == QDialog::Accepted && located > 0)
    {
        chat_.locate_message(conversation, located);
    }
}
