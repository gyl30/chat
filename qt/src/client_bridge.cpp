#include "client_bridge.hpp"
#include "download_tasks.hpp"
#include "sdk_conversion.hpp"

#include <QSysInfo>

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <expected>
#include <string>
#include <utility>
#include <vector>

#include <QByteArray>
#include <QMetaType>
#include <QPointer>
#include <QStandardPaths>

#include <chat/client.hpp>
#include <chat/error_text.hpp>

client_bridge::client_bridge(QObject* parent)
    : QObject(parent),
      client_(std::make_unique<chat::client>(events(), to_utf8(QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation))))
{
    downloads_ = new download_tasks(*this);
    qRegisterMetaType<chat::avatar_state>();
    qRegisterMetaType<chat::group_join_request_state>();
    qRegisterMetaType<QList<conversation_data>>();
    qRegisterMetaType<QList<pending_request>>();
    qRegisterMetaType<conversation_data>();
    qRegisterMetaType<read_positions>();
    qRegisterMetaType<message_data>();
    qRegisterMetaType<send_status>();
    qRegisterMetaType<QList<message_data>>();
    qRegisterMetaType<QList<reaction_data>>();
    qRegisterMetaType<QList<mention_data>>();
    qRegisterMetaType<QList<member_data>>();
    qRegisterMetaType<QList<user_data>>();
    qRegisterMetaType<presence_data>();
    qRegisterMetaType<QList<presence_data>>();
}

chat::client_events client_bridge::events()
{
    auto post = [this](auto function) { post_result(connection_generation_.load(), std::move(function)); };
    return {
        .connected = [this] { emit connected(); },
        .disconnected =
            [this]
        {
            ++connection_generation_;
            emit disconnected();
        },
        .login_revoked = [this] { emit login_revoked(); },
        .login_sessions_changed = [this, post] { post([this] { emit login_sessions_changed(); }); },
        .contacts_changed =
            [this, post]
        {
            post(
                [this]
                {
                    get_contacts();
                    get_conversations();
                });
        },
        .friendship_changed = [this, post] { post([this] { emit friendship_changed(); }); },
        .error_reported = [this](chat::error const& value) { emit error(display_error(value)); },
        .outbox_changed = [this, post](chat::pending_text item) { post([this, item = std::move(item)] { publish_pending_text(item); }); },
        .message_received = [this, post](chat::message message)
        { post([this, message = std::move(message)] { emit message_received(to_message_data(message, friend_remark_)); }); },
        .message_updated = [this, post](chat::message value)
        { post([this, value = std::move(value)] { emit message_updated(value.conversation, to_message_data(value, friend_remark_), {}); }); },
        .messages_read = [this, post](std::int64_t conversation, std::int64_t user, std::int64_t message)
        { post([this, conversation, user, message] { emit messages_read(conversation, user, message); }); },
        .view_changed =
            [this, post](chat::conversation_view_event view)
        {
            post(
                [this, view = std::move(view)]
                {
                    if (view.action == "notifications")
                    {
                        emit notifications_changed(view.conversation, static_cast<chat::notification_level>(*view.level), *view.until);
                    }
                    emit personal_view_changed(view.conversation, from_utf8(view.action), view.through.value_or(0));
                });
        },
        .conversation_changed =
            [this, post](std::int64_t id, bool removed)
        {
            post(
                [this, id, removed]
                {
                    if (removed)
                    {
                        ++conversations_generation_;
                    }
                    emit conversation_changed(id, removed);
                });
        },
        .presence_changed = [this, post](chat::presence value) { post([this, value] { emit presence_changed(to_presence_data(value)); }); },
        .typing_changed = [this, post](chat::typing_event value)
        { post([this, value = std::move(value)] { emit typing_changed(value.conversation, value.user, from_utf8(value.username), value.typing); }); },
        .avatar_changed = [this, post](std::int64_t user, chat::avatar_state state)
        { post([this, user, state] { emit avatar_changed(user, state); }); },
        .reaction_changed =
            [this, post](chat::reaction_update value)
        {
            post([this, value = std::move(value)]
                 { emit reaction_changed(value.conversation, value.message, value.reaction_revision, to_reactions(value.reactions), {}); });
        },
        .poll_changed = [this, post](chat::poll_update update) { post([this, update = std::move(update)] { emit poll_changed(update); }); },
        .bookmark_changed = [this, post](std::int64_t message) { post([this, message] { emit bookmark_changed(message); }); },
        .join_request_changed = [this, post](chat::group_join_request_event value)
        { post([this, value] { emit group_join_request_changed(value.conversation, value.user, value.state); }); },
        .profile_changed =
            [this, post](std::int64_t id)
        {
            post(
                [this, id]
                {
                    get_contacts();
                    get_conversations();
                    get_friend_requests();
                    get_user_profile(id);
                    emit profile_changed(id);
                });
        },
    };
}

client_bridge::~client_bridge() { client_.reset(); }

void client_bridge::connect_to_server(QString const& url)
{
    ++connection_generation_;
    member_requests_.clear();
    client_->connect(to_utf8(url));
}

void client_bridge::close(bool keep_local_account)
{
    ++connection_generation_;
    member_requests_.clear();
    client_->close(keep_local_account);
}

void client_bridge::authenticate(QString const& username, QString const& password)
{
    auto done = deliver(
        [this](auto result)
        {
            if (!result)
            {
                emit authentication_finished(false, 0, display_error(result.error()), result.error().kind == chat::error_kind::kTransport, {});
                return;
            }
            emit authentication_finished(result->authenticated, result->user, {}, false, result->avatar);
        });
    if (password.isEmpty())
    {
        client_->resume_session(to_utf8(username), std::move(done));
        return;
    }
    client_->authenticate(to_utf8(username),
                          to_utf8(password),
                          to_utf8(QSysInfo::prettyProductName().left(32)),
                          to_utf8(QSysInfo::kernelType().left(10) + QStringLiteral(" desktop")),
                          std::move(done));
}

quint64 client_bridge::get_login_sessions()
{
    auto const request = ++login_sessions_request_;
    client_->get_login_sessions(
        deliver([this, request](auto result) mutable
                { emit login_sessions_received(request, result ? std::move(*result) : std::vector<chat::login_session>{}, error_text(result)); }));
    return request;
}

chat::result_handler<bool> client_bridge::login_management_result(QString success)
{
    return deliver([this, success = std::move(success)](auto result)
                   { emit login_management_finished(result ? success : display_error(result.error()), result.has_value()); });
}

void client_bridge::revoke_login_session(qint64 id) { client_->revoke_login_session(id, login_management_result(QStringLiteral("该会话已退出"))); }

void client_bridge::revoke_other_login_sessions() { client_->revoke_other_login_sessions(login_management_result(QStringLiteral("其他会话已退出"))); }

void client_bridge::change_password(QString const& current, QString const& replacement)
{
    client_->change_password(to_utf8(current), to_utf8(replacement), login_management_result(QStringLiteral("密码已修改，其他会话已退出")));
}

void client_bridge::logout_session()
{
    client_->logout_session([this](auto result) { emit logout_finished(error_text(result)); });
}

void client_bridge::register_user(QString const& username, QString const& password)
{
    client_->register_user(to_utf8(username), to_utf8(password), deliver([this](auto result) { emit registration_finished(error_text(result)); }));
}

void client_bridge::get_conversations() { get_conversations_page({}, {}, ++conversations_generation_); }

void client_bridge::get_conversations_page(std::optional<chat::conversation_cursor> before,
                                           QList<conversation_data> conversations,
                                           std::uint64_t generation)
{
    client_->get_conversations(before,
                               true,
                               deliver(
                                   [this, generation, conversations = std::move(conversations)](auto result) mutable
                                   {
                                       if (generation != conversations_generation_)
                                       {
                                           return;
                                       }
                                       if (!result)
                                       {
                                           emit conversations_received({}, display_error(result.error()));
                                           return;
                                       }
                                       for (auto const& item : result->conversations)
                                       {
                                           auto value = to_conversation_data(item, friend_remark_);
                                           if (std::ranges::find(conversations, value.id, &conversation_data::id) == conversations.end())
                                           {
                                               conversations.push_back(std::move(value));
                                           }
                                       }
                                       if (result->next)
                                       {
                                           get_conversations_page(result->next, std::move(conversations), generation);
                                           return;
                                       }
                                       conversation_folder_list folders;
                                       for (auto const& folder : result->folders)
                                       {
                                           folders.append({folder.id, from_utf8(folder.name)});
                                       }
                                       emit conversation_folders_received(std::move(folders));
                                       emit conversations_received(std::move(conversations), {});
                                   }));
}

void client_bridge::change_history_view(qint64 conversation, bool hide)
{
    if (hide)
    {
        client_->hide_conversation(conversation, report_failure());
        return;
    }
    client_->get_messages({.conversation = conversation},
                          deliver(
                              [this, conversation](auto r)
                              {
                                  if (!r)
                                  {
                                      emit error(display_error(r.error()));
                                      return;
                                  }
                                  emit clear_boundary_ready(conversation, r->messages.empty() ? r->visible_after : r->messages.back().id);
                              }));
}
void client_bridge::clear_history(qint64 conversation, qint64 through)
{
    client_->clear_history(conversation,
                           through,
                           deliver(
                               [this, conversation](auto r)
                               {
                                   if (r)
                                   {
                                       emit personal_view_changed(conversation, QStringLiteral("clear"), *r);
                                   }
                                   else
                                   {
                                       emit error(display_error(r.error()));
                                   }
                               }));
}
void client_bridge::set_notification_level(qint64 conversation, chat::notification_level level, qint64 until)
{
    client_->set_notification_level(conversation, level, until, report_failure());
}
void client_bridge::create_conversation_folder(QString name) { client_->create_conversation_folder(to_utf8(name), report_failure()); }
void client_bridge::rename_conversation_folder(qint64 folder, QString name)
{
    client_->rename_conversation_folder(folder, to_utf8(name), report_failure());
}
void client_bridge::delete_conversation_folder(qint64 folder) { client_->delete_conversation_folder(folder, report_failure()); }
void client_bridge::reorder_conversation_folder(qint64 folder, bool up) { client_->reorder_conversation_folder(folder, up, report_failure()); }
void client_bridge::move_conversation_to_folder(qint64 conversation, qint64 folder)
{
    client_->move_conversation_to_folder(conversation, folder, report_failure());
}
void client_bridge::mark_read_scope(qint64 conversation, qint64 folder)
{
    client_->mark_conversations_read(
        conversation > 0 ? std::optional(conversation) : std::nullopt, folder >= 0 ? std::optional(folder) : std::nullopt, report_failure());
}
void client_bridge::set_unread_mark(qint64 conversation, bool marked) { client_->set_unread_mark(conversation, marked, report_failure()); }
void client_bridge::set_conversation_pinned(qint64 conversation, bool pinned)
{
    client_->set_conversation_pinned(conversation,
                                     pinned,
                                     deliver(
                                         [this, conversation](auto result)
                                         {
                                             if (result)
                                             {
                                                 ++conversations_generation_;
                                             }
                                             emit pin_finished(conversation, result ? *result : false, error_text(result));
                                         }));
}

void client_bridge::set_group_pinned_message(qint64 conversation, std::optional<qint64> message)
{
    auto finished = deliver(
        [this, conversation](auto result)
        {
            if (result)
            {
                ++conversations_generation_;
            }
            emit group_pin_finished(conversation, error_text(result));
        });
    if (message)
    {
        client_->pin_group_message(conversation, *message, std::move(finished));
    }
    else
    {
        client_->unpin_group_message(conversation, std::move(finished));
    }
}

void client_bridge::open_direct_conversation(qint64 user, QString username)
{
    client_->open_direct_conversation(user,
                                      deliver(
                                          [this, user, username = std::move(username)](auto result)
                                          {
                                              conversation_data value;
                                              if (result)
                                              {
                                                  value.id = *result;
                                                  value.user = user;
                                                  value.username = username;
                                              }
                                              emit conversation_opened(value, error_text(result));
                                          }));
}

void client_bridge::create_group(QString title, QList<qint64> members)
{
    std::vector<std::int64_t> values(members.begin(), members.end());
    auto request_title = to_utf8(title);
    client_->create_group(std::move(request_title),
                          std::move(values),
                          deliver(
                              [this, title = std::move(title), count = members.size() + 1](auto result)
                              {
                                  conversation_data value;
                                  if (result)
                                  {
                                      value.id = *result;
                                      value.group = true;
                                      value.username = title;
                                      value.member_count = count;
                                  }
                                  emit conversation_opened(value, error_text(result));
                              }));
}

void client_bridge::join_group(QString token)
{
    client_->join_group(to_utf8(token),
                        deliver(
                            [this](auto result)
                            {
                                conversation_data value;
                                if (result && result->state == chat::group_join_state::kPending)
                                {
                                    emit group_join_feedback(QStringLiteral("已申请加入 %1，等待管理员处理").arg(from_utf8(result->title)));
                                    return;
                                }
                                if (result)
                                {
                                    ++conversations_generation_;
                                    value.id = result->conversation;
                                    value.group = true;
                                    value.username = from_utf8(result->title);
                                    value.member_count = result->member_count;
                                }
                                emit conversation_opened(value, error_text(result));
                                if (result)
                                {
                                    emit group_join_feedback((result->state == chat::group_join_state::kMember ? QStringLiteral("你已是 %1 的成员")
                                                                                                               : QStringLiteral("已加入 %1"))
                                                                 .arg(value.username));
                                }
                            }));
}

void client_bridge::group_invite(qint64 conversation, std::optional<bool> create)
{
    auto finished = deliver(
        [this, conversation, create](auto result)
        {
            auto const error = error_text(result);
            if (create.has_value())
            {
                if (result)
                {
                    ++conversations_generation_;
                }
                emit group_action_finished(conversation, false, error);
            }
            emit group_invite_received(conversation, result && *result ? from_utf8(**result) : QString{}, error);
        });
    if (!create)
    {
        client_->get_group_invite(conversation, std::move(finished));
    }
    else if (*create)
    {
        client_->create_group_invite(conversation, std::move(finished));
    }
    else
    {
        client_->revoke_group_invite(conversation, std::move(finished));
    }
}

void client_bridge::set_group_join_approval(qint64 conversation, bool required)
{
    client_->set_group_join_approval(conversation, required, group_action_result(conversation));
}

void client_bridge::get_group_join_requests(qint64 conversation, qint64 before)
{
    client_->get_group_join_requests(
        conversation,
        before > 0 ? std::optional<std::int64_t>(before) : std::nullopt,
        deliver(
            [this, conversation, before](auto result)
            {
                QList<pending_request> values;
                if (result)
                {
                    for (auto const& request : result->requests)
                    {
                        values.push_back({to_user_data(request.applicant), request.created_at});
                    }
                }
                emit group_join_requests_received(
                    conversation, std::move(values), result ? result->next.value_or(0) : 0, before > 0, error_text(result));
            }));
}

void client_bridge::respond_group_join_request(qint64 conversation, qint64 user, bool accept)
{
    client_->respond_group_join_request(conversation,
                                        user,
                                        accept,
                                        deliver(
                                            [this, conversation, user, accept](auto result)
                                            {
                                                if (result)
                                                {
                                                    ++conversations_generation_;
                                                }
                                                emit group_join_response_finished(conversation, user, accept, error_text(result));
                                            }));
}

void client_bridge::get_members(qint64 conversation)
{
    auto const request = ++member_request_;
    member_requests_.insert(conversation, request);
    client_->get_members(conversation,
                         deliver(
                             [this, conversation, request](auto result)
                             {
                                 if (member_requests_.value(conversation) != request)
                                 {
                                     return;
                                 }
                                 member_requests_.remove(conversation);
                                 if (!result)
                                 {
                                     emit members_received(conversation, {}, display_error(result.error()));
                                     return;
                                 }
                                 QList<member_data> values;
                                 for (auto const& user : *result)
                                 {
                                     values.push_back(to_member_data(user));
                                 }
                                 emit members_received(conversation, std::move(values), {});
                             }));
}

void client_bridge::set_group_admin(qint64 conversation, qint64 user, bool admin)
{
    client_->set_group_admin(conversation, user, admin, group_action_result(conversation));
}

void client_bridge::rename_group(qint64 conversation, QString title)
{
    client_->rename_group(conversation, to_utf8(title), group_action_result(conversation));
}

void client_bridge::set_group_description(qint64 conversation, QString text)
{
    client_->set_group_description(conversation, to_utf8(text), group_action_result(conversation));
}
void client_bridge::set_group_avatar(qint64 group, QByteArray data)
{
    auto done = deliver([this, group](auto r) { emit group_action_finished(group, false, error_text(r)); });
    if (data.isEmpty())
    {
        client_->clear_group_avatar(group, std::move(done));
    }
    else
    {
        client_->set_group_avatar(group, std::string(data.constData(), data.size()), std::move(done));
    }
}
void client_bridge::set_group_announcement(qint64 conversation, QString text)
{
    client_->set_group_announcement(conversation, to_utf8(text), group_action_result(conversation));
}

void client_bridge::transfer_group_owner(qint64 conversation, qint64 user)
{
    client_->transfer_group_owner(conversation, user, group_action_result(conversation));
}

void client_bridge::set_group_mute(qint64 conversation, bool muted)
{
    client_->set_group_mute(conversation, muted, group_action_result(conversation));
}
void client_bridge::set_group_member_mute(qint64 conversation, qint64 user, qint64 seconds)
{
    client_->set_group_member_mute(conversation, user, seconds, group_action_result(conversation));
}
void client_bridge::dissolve_group(qint64 conversation) { client_->dissolve_group(conversation, group_action_result(conversation, true)); }
void client_bridge::remove_group_member(qint64 conversation, qint64 user)
{
    client_->remove_group_member(conversation, user, group_action_result(conversation));
}

void client_bridge::invite_group_members(qint64 conversation, QList<qint64> members)
{
    client_->invite_group_members(conversation, std::vector<std::int64_t>(members.begin(), members.end()), group_action_result(conversation));
}

void client_bridge::leave_group(qint64 conversation) { client_->leave_group(conversation, group_action_result(conversation, true)); }

std::function<void(std::expected<bool, chat::error>)> client_bridge::group_action_result(qint64 conversation, bool leaving)
{
    return deliver(
        [this, conversation, leaving](auto result)
        {
            if (result)
            {
                ++conversations_generation_;
            }
            emit group_action_finished(conversation, leaving && result.has_value(), error_text(result));
        });
}

void client_bridge::set_friend_remark(qint64 user, QString remark) { client_->set_friend_remark(user, to_utf8(remark), report_failure()); }
void client_bridge::move_friend(qint64 user, QString group) { client_->move_friend(user, to_utf8(group), report_failure()); }
void client_bridge::create_friend_group(QString name) { client_->create_friend_group(to_utf8(name), report_failure()); }
void client_bridge::rename_friend_group(QString group, QString name)
{
    client_->rename_friend_group(to_utf8(group), to_utf8(name), report_failure());
}
void client_bridge::delete_friend_group(QString group) { client_->delete_friend_group(to_utf8(group), report_failure()); }
void client_bridge::get_contacts()
{
    client_->get_contacts(deliver_latest(contacts_generation_,
                                         [this](auto result)
                                         {
                                             if (!result)
                                             {
                                                 emit contacts_received({}, display_error(result.error()));
                                                 return;
                                             }

                                             QList<user_data> contacts;
                                             contacts.reserve(static_cast<qsizetype>(result->users.size()));
                                             for (auto const& item : result->users)
                                             {
                                                 contacts.push_back(to_contact_data(item));
                                             }
                                             QStringList groups;
                                             for (auto const& name : result->groups)
                                             {
                                                 groups.append(from_utf8(name));
                                             }
                                             emit friend_groups_received(std::move(groups));
                                             emit contacts_received(std::move(contacts), {});
                                         }));
}

void client_bridge::get_user_profile(qint64 user)
{
    client_->get_user_profile(user,
                              deliver(
                                  [this, user](auto result)
                                  {
                                      if (!result)
                                      {
                                          emit error(display_error(result.error()));
                                          return;
                                      }
                                      emit profile_received(
                                          user, from_utf8(result->username), from_utf8(result->nickname), from_utf8(result->signature));
                                  }));
}
void client_bridge::set_user_profile(QString nickname, QString signature)
{
    client_->set_user_profile(to_utf8(nickname), to_utf8(signature), report_failure());
}

void client_bridge::get_presence()
{
    client_->get_presence(deliver(
        [this](auto result)
        {
            if (!result)
            {
                emit presences_received({}, display_error(result.error()));
                return;
            }

            QList<presence_data> users;
            users.reserve(static_cast<qsizetype>(result->size()));
            for (auto const& item : *result)
            {
                users.push_back(to_presence_data(item));
            }
            emit presences_received(std::move(users), {});
        }));
}

void client_bridge::get_messages(qint64 conversation, history_page page, qint64 cursor)
{
    chat::history_query query{.conversation = conversation, .capture_unread = page == history_page::kUnread};
    if (page == history_page::kOlder)
    {
        query.before = cursor;
    }
    else if (page == history_page::kNewer || page == history_page::kRefresh)
    {
        query.after = cursor;
    }
    else if (page == history_page::kAround)
    {
        query.around = cursor;
    }
    auto receive = deliver_latest(
        messages_generation_,
        [this, conversation, page](auto result) mutable
        {
            if (!result)
            {
                if (result.error().kind == chat::error_kind::kTransport)
                {
                    return;
                }
                if (page != history_page::kAround && result.error().is(chat::rpc_error::kConversationUnavailable))
                {
                    emit conversation_changed(conversation, true);
                    return;
                }
                emit messages_received(conversation, {}, {}, page, false, false, {}, display_error(result.error()));
                return;
            }
            auto messages = to_messages(result->messages, friend_remark_);
            auto positions = to_read_positions(result->read_positions);
            emit history_boundary(
                conversation, result->visible_after, (page == history_page::kRefresh || page == history_page::kLatest) && result->hidden);
            emit messages_received(
                conversation, std::move(messages), std::move(positions), page, result->has_more, result->has_newer, result->first_unread, {});
        });
    client_->get_messages(std::move(query), std::move(receive));
}

void client_bridge::set_typing(qint64 conversation, bool typing)
{
    client_->set_typing(conversation, typing, [](auto) {});
}

void client_bridge::create_poll(qint64 room, qint64 request, QString question, QStringList options, chat::poll_settings settings)
{
    std::vector<std::string> labels;
    for (auto const& label : options)
    {
        labels.push_back(to_utf8(label));
    }
    client_->create_poll(room,
                         to_utf8(question),
                         std::move(labels),
                         std::move(settings),
                         request,
                         deliver(
                             [this, request](auto result)
                             {
                                 if (result)
                                 {
                                     emit message_received(to_message_data(*result, friend_remark_));
                                 }
                                 const bool refused = !result && (result.error().is(chat::rpc_error::kInvalidParams) ||
                                                                  result.error().is(chat::rpc_error::kGroupSpeechMuted));
                                 emit poll_created(request, error_text(result), refused);
                             }));
}
chat::result_handler<chat::poll_state> client_bridge::poll_result(quint64 request, qint64 room, qint64 message, bool write)
{
    return deliver(
        [this, request, room, message, write](auto result)
        {
            emit poll_received(request, room, message, result ? *result : chat::poll_state{}, error_text(result));
            if (write)
            {
                emit poll_write_finished(room, message, error_text(result));
            }
            if (result && write)
            {
                emit poll_changed({room, message, result->summary});
            }
        });
}
void client_bridge::refresh_live_poll(qint64 room, qint64 message)
{
    client_->get_messages({.conversation = room, .after = message - 1},
                          deliver(
                              [this, room, message](auto result)
                              {
                                  if (!result || result->messages.empty() || result->messages.front().id != message)
                                  {
                                      return;
                                  }
                                  auto const& m = result->messages.front();
                                  if (m.deleted)
                                  {
                                      emit message_updated(room, to_message_data(m, friend_remark_), {});
                                  }
                                  else if (m.poll)
                                  {
                                      emit poll_changed({room, m.id, *m.poll});
                                  }
                              }));
}

quint64 client_bridge::get_poll(qint64 room, qint64 message)
{
    auto request = ++content_request_;
    client_->get_poll(room, message, poll_result(request, room, message, false));
    return request;
}
quint64 client_bridge::vote_poll(qint64 room, qint64 message, qint64 choice)
{
    auto request = ++content_request_;
    client_->vote_poll(room, message, choice, poll_result(request, room, message, true));
    return request;
}
quint64 client_bridge::close_poll(qint64 room, qint64 message)
{
    auto request = ++content_request_;
    client_->close_poll(room, message, poll_result(request, room, message, true));
    return request;
}
quint64 client_bridge::get_poll_voters(qint64 room, qint64 message, qint64 choice, qint64 after)
{
    auto request = ++content_request_;
    client_->get_poll_voters(
        room,
        message,
        choice,
        after,
        deliver([this, request, message, choice, after](auto result)
                { emit voters_received(request, message, choice, after, result ? *result : chat::poll_voters{}, error_text(result)); }));
    return request;
}
quint64 client_bridge::get_bundle(qint64 conversation, qint64 message, qint64 after)
{
    auto request = ++content_request_;
    client_->get_forwarded_messages(
        conversation,
        message,
        after,
        deliver([this, request, conversation, message](auto result)
                { emit bundle_received(request, conversation, message, result ? *result : chat::forwarded_page{}, error_text(result)); }));
    return request;
}
void client_bridge::forward_bundle(qint64 target, QList<qint64> messages)
{
    client_->forward_bundle(target,
                            {messages.begin(), messages.end()},
                            chat::client::new_client_id(),
                            deliver(
                                [this](auto result)
                                {
                                    if (result)
                                    {
                                        emit message_received(to_message_data(*result, friend_remark_));
                                    }
                                    else
                                    {
                                        emit error(display_error(result.error()));
                                    }
                                }));
}
void client_bridge::forward_to_contact(qint64 peer, QList<qint64> messages, bool bundle)
{
    client_->open_direct_conversation(peer,
                                      deliver(
                                          [this, messages = std::move(messages), bundle](auto result)
                                          {
                                              if (!result)
                                              {
                                                  emit error(display_error(result.error()));
                                              }
                                              else if (bundle)
                                              {
                                                  forward_bundle(*result, messages);
                                              }
                                              else
                                              {
                                                  forward_messages(*result, messages);
                                              }
                                          }));
}

void client_bridge::forward_messages(qint64 target, QList<qint64> messages)
{
    if (messages.isEmpty())
    {
        return;
    }
    auto const source = messages.takeFirst();
    client_->forward_message(
        target,
        source,
        chat::client::new_client_id(),
        deliver(
            [this, target, messages = std::move(messages)](auto result)
            {
                if (!result)
                {
                    emit error(QStringLiteral("转发中断，剩余 %1 条尚未确认。%2").arg(messages.size() + 1).arg(display_error(result.error())));
                    return;
                }
                emit message_received(to_message_data(*result, friend_remark_));
                forward_messages(target, messages);
            }));
}

void client_bridge::send_message(qint64 conversation, QString text, qint64 reply_to, qint64 client_id, qint64 revision, chat::text_options options)
{
    client_->send_message(
        {
            .conversation = conversation,
            .text = to_utf8(text),
            .reply_to = reply_to,
            .client_id = client_id,
            .draft_revision = revision,
            .options = options,
        },
        [this, client_id](auto result)
        {
            auto error = error_text(result);
            QMetaObject::invokeMethod(this, [this, client_id, error = std::move(error)] { emit text_saved(client_id, error); }, Qt::QueuedConnection);
        });
}

void client_bridge::save_draft(qint64 user, qint64 conversation, qint64 revision, qint64 reply, QString text, chat::text_options options)
{
    client_->save_draft(user, {conversation, revision, reply, to_utf8(text), options}, report_failure());
}

void client_bridge::restore_drafts(qint64 user)
{
    client_->load_drafts(
        user,
        deliver(
            [this, user](auto result) mutable
            {
                if (!result)
                {
                    emit error(display_error(result.error()));
                    return;
                }
                QList<qint64> referenced;
                for (auto const& value : *result)
                {
                    if (value.reply)
                    {
                        referenced.push_back(value.conversation);
                    }
                }
                emit drafts_restored(user, std::move(*result));
                if (referenced.isEmpty())
                {
                    return;
                }
                client_->get_message_search_scopes(deliver(
                    [this, referenced = std::move(referenced)](auto scopes) mutable
                    {
                        if (scopes)
                        {
                            referenced.removeIf([&](auto id)
                                                { return std::ranges::find(*scopes, id, &chat::message_search_scope::id) != scopes->end(); });
                            emit draft_conversations_unavailable(referenced);
                        }
                    }));
            }));
}

void client_bridge::validate_draft_reply(qint64 conversation, qint64 anchor, qint64 revision)
{
    client_->get_messages({.conversation = conversation, .around = anchor},
                          deliver(
                              [this, conversation, anchor, revision](auto result)
                              {
                                  if (!result && !result.error().is(chat::rpc_error::kConversationUnavailable))
                                  {
                                      return;
                                  }
                                  if (result)
                                  {
                                      for (auto const& message : result->messages)
                                      {
                                          if (message.id == anchor && !message.deleted)
                                          {
                                              emit draft_reply_validated(
                                                  conversation, anchor, revision, to_message_data(message, friend_remark_), false);
                                              return;
                                          }
                                      }
                                  }
                                  emit draft_reply_validated(conversation, anchor, revision, {}, true);
                              }));
}

void client_bridge::publish_pending_text(chat::pending_text const& item)
{
    QString rejection;
    if (item.state == chat::outbox_state::kFailed)
    {
        rejection = item.rejection == std::to_underlying(chat::rpc_error::kConversationUnavailable) ? QStringLiteral("会话不可用")
                    : item.rejection == std::to_underlying(chat::rpc_error::kGroupSpeechMuted)      ? QStringLiteral("群聊禁言，解除后可手动重试")
                                                                                                    : QStringLiteral("服务器拒绝了消息");
    }
    emit pending_text_changed(item.conversation,
                              item.client_id,
                              from_utf8(item.text),
                              item.reply_to,
                              item.created,
                              item.state == chat::outbox_state::kSending,
                              std::move(rejection),
                              item.rejection == std::to_underlying(chat::rpc_error::kConversationUnavailable),
                              item.options);
}

void client_bridge::restore_texts()
{
    client_->get_pending_texts(deliver(
        [this](auto result)
        {
            if (!result)
            {
                emit error(display_error(result.error()));
                return;
            }
            QList<qint64> ids;
            ids.reserve(static_cast<qsizetype>(result->size()));
            for (auto const& item : *result)
            {
                ids.push_back(item.client_id);
                publish_pending_text(item);
            }
            emit pending_texts_restored(std::move(ids));
        }));
}

void client_bridge::change_pending_text(qint64 client_id, bool discard)
{
    auto handler = deliver(
        [this, client_id, discard](auto result)
        {
            if (!result)
            {
                emit error(display_error(result.error()));
            }
            else if (discard)
            {
                emit pending_text_discarded(client_id);
            }
            else
            {
                restore_texts();
            }
        });
    if (discard)
    {
        client_->discard_text(client_id, std::move(handler));
    }
    else
    {
        client_->retry_text(client_id, std::move(handler));
    }
}

chat::result_handler<chat::message> client_bridge::message_update_result(qint64 conversation)
{
    return deliver([this, conversation](auto result)
                   { emit message_updated(conversation, result ? to_message_data(*result, friend_remark_) : message_data{}, error_text(result)); });
}

void client_bridge::delete_message(qint64 conversation, qint64 message)
{
    client_->delete_message(conversation, message, message_update_result(conversation));
}

void client_bridge::edit_message(qint64 conversation, qint64 message, QString text)
{
    client_->edit_message(conversation, message, to_utf8(text), message_update_result(conversation));
}

void client_bridge::set_message_reaction(qint64 conversation, qint64 message, QString emoji)
{
    client_->set_message_reaction(conversation,
                                  message,
                                  to_utf8(emoji),
                                  deliver(
                                      [this, conversation, message](auto result) mutable
                                      {
                                          emit reaction_changed(conversation,
                                                                message,
                                                                result ? result->reaction_revision : 0,
                                                                result ? to_reactions(result->reactions) : QList<reaction_data>{},
                                                                error_text(result));
                                      }));
}

void client_bridge::search_users(QString query, quint64 request)
{
    client_->search_users(to_utf8(query),
                          deliver(
                              [this, request](auto result)
                              {
                                  if (!result)
                                  {
                                      emit users_received({}, display_error(result.error()), request);
                                      return;
                                  }

                                  QList<user_data> users;
                                  users.reserve(static_cast<qsizetype>(result->size()));
                                  for (auto const& item : *result)
                                  {
                                      users.push_back(to_user_data(item));
                                  }
                                  emit users_received(std::move(users), {}, request);
                              }));
}

void client_bridge::search_messages(qint64 conversation, QString query, qint64 before)
{
    auto request_query = to_utf8(query);
    client_->get_messages(
        {
            .conversation = conversation,
            .before = before > 0 ? std::optional<std::int64_t>{before} : std::nullopt,
            .query = std::move(request_query),
        },
        deliver_latest(search_generation_,
                       [this, conversation, query = std::move(query), before](auto result)
                       {
                           if (!result)
                           {
                               emit message_search_received(conversation, query, before, {}, {}, false, display_error(result.error()));
                               return;
                           }
                           emit message_search_received(conversation,
                                                        query,
                                                        before,
                                                        to_messages(result->messages, friend_remark_),
                                                        to_read_positions(result->read_positions),
                                                        result->has_more,
                                                        {});
                       }));
}

quint64 client_bridge::get_message_bookmark(qint64 message)
{
    auto const request = ++bookmark_request_;
    client_->get_message_bookmark(
        message, deliver([this, request](auto result) { emit bookmark_state_received(request, result && result->bookmarked, error_text(result)); }));
    return request;
}

void client_bridge::set_message_bookmark(qint64 message, bool bookmarked)
{
    client_->set_message_bookmark(
        message, bookmarked, deliver([this, message, bookmarked](auto result) { emit bookmark_saved(message, bookmarked, error_text(result)); }));
}

quint64 client_bridge::list_message_bookmarks(QString const& query, qint64 before)
{
    auto const request = ++bookmark_request_;
    client_->list_message_bookmarks(
        to_utf8(query),
        before ? std::optional<std::int64_t>(before) : std::nullopt,
        deliver([this, request](auto result) mutable
                { emit bookmarks_received(request, result ? std::move(*result) : chat::bookmark_page{}, error_text(result)); }));
    return request;
}

quint64 client_bridge::search_all_messages(chat::message_search_filter const& filter, qint64 before)
{
    auto request = ++global_search_request_;
    client_->search_all_messages(filter,
                                 before ? std::optional<std::int64_t>{before} : std::nullopt,
                                 deliver(
                                     [this, request](auto result) mutable
                                     {
                                         if (result)
                                         {
                                             emit global_search_received(request, std::move(*result), {});
                                         }
                                         else
                                         {
                                             emit global_search_received(request, {}, display_error(result.error()));
                                         }
                                     }));
    return request;
}

quint64 client_bridge::get_message_search_scopes()
{
    auto const request = ++global_search_request_;
    client_->get_message_search_scopes(deliver(
        [this, request](auto result) mutable
        {
            emit message_search_scopes_received(request, result ? std::move(*result) : std::vector<chat::message_search_scope>{}, error_text(result));
        }));
    return request;
}

quint64 client_bridge::find_search_senders(QString query)
{
    auto const request = ++global_search_request_;
    search_users(std::move(query), request);
    return request;
}

quint64 client_bridge::get_search_context(qint64 conversation, qint64 anchor)
{
    auto request = ++global_search_request_;
    client_->get_messages({.conversation = conversation, .around = anchor},
                          deliver(
                              [this, request, anchor](auto result)
                              {
                                  emit search_context_received(request,
                                                               anchor,
                                                               result ? to_messages(result->messages, friend_remark_) : QList<message_data>{},
                                                               result ? to_read_positions(result->read_positions) : read_positions{},
                                                               error_text(result),
                                                               !result && result.error().is(chat::rpc_error::kConversationUnavailable));
                              }));
    return request;
}

void client_bridge::get_history(qint64 conversation, chat::message_category category, QString query, qint64 before)
{
    auto receive = deliver_latest(history_generation_,
                                  [this, conversation](auto result)
                                  {
                                      if (!result)
                                      {
                                          emit history_received(conversation, {}, false, display_error(result.error()));
                                          return;
                                      }
                                      emit history_received(conversation, to_messages(result->messages, friend_remark_), result->has_more, {});
                                  });
    client_->get_messages(
        {
            .conversation = conversation,
            .before = before > 0 ? std::optional<std::int64_t>{before} : std::nullopt,
            .query = query.isEmpty() ? std::nullopt : std::optional(to_utf8(query)),
            .category = category,
        },
        std::move(receive));
}

void client_bridge::get_history_head(qint64 conversation,
                                     chat::message_category category,
                                     QObject& receiver,
                                     std::function<void(std::expected<qint64, chat::error>)> callback)
{
    client_->get_messages({.conversation = conversation, .limit = 1, .category = category},
                          deliver(
                              [owner = QPointer(&receiver), callback = std::move(callback)](auto result)
                              {
                                  if (!owner)
                                  {
                                      return;
                                  }
                                  if (!result)
                                  {
                                      callback(std::unexpected(std::move(result.error())));
                                      return;
                                  }
                                  callback(result->messages.empty() ? std::expected<qint64, chat::error>{} : result->messages.front().id);
                              }));
}

std::function<void(std::expected<chat::friendship_result, chat::error>)> client_bridge::friend_request_result(qint64 user)
{
    return deliver([this, user](auto result) { emit friend_request_finished(user, error_text(result)); });
}

void client_bridge::add_contact(qint64 user) { client_->send_friend_request(user, friend_request_result(user)); }

void client_bridge::get_friend_requests()
{
    client_->get_friend_requests(deliver_latest(friend_requests_generation_,
                                                [this](auto result)
                                                {
                                                    QList<pending_request> incoming, outgoing;
                                                    if (!result)
                                                    {
                                                        emit friend_requests_received({}, {}, display_error(result.error()));
                                                        return;
                                                    }
                                                    for (auto const& request : result->incoming)
                                                    {
                                                        incoming.push_back({to_user_data(request.user), request.created_at});
                                                    }
                                                    for (auto const& request : result->outgoing)
                                                    {
                                                        outgoing.push_back({to_user_data(request.user), request.created_at});
                                                    }
                                                    emit friend_requests_received(std::move(incoming), std::move(outgoing), {});
                                                }));
}

void client_bridge::respond_friend_request(qint64 user, bool accept) { client_->respond_friend_request(user, accept, friend_request_result(user)); }

void client_bridge::cancel_friend_request(qint64 user) { client_->cancel_friend_request(user, friend_request_result(user)); }

void client_bridge::remove_contact(qint64 user)
{
    client_->remove_contact(user, deliver([this](auto result) { emit contact_removed(error_text(result)); }));
}

void client_bridge::mark_read(qint64 user, qint64 message)
{
    client_->mark_read(user, message, deliver([this, user](auto result) { emit read_marked(user, result ? *result : 0, error_text(result)); }));
}

void client_bridge::get_avatar(qint64 user, qint64 revision)
{
    auto done = deliver(
        [this, user, revision](auto result)
        {
            if (!result)
            {
                emit avatar_received(user, {revision, true}, {});
                return;
            }
            emit avatar_received(user, result->state, QByteArray(result->data.data(), result->data.size()));
        });
    if (user < 0)
    {
        client_->get_group_avatar(-user, revision, std::move(done));
    }
    else
    {
        client_->get_avatar(user, revision, std::move(done));
    }
}

void client_bridge::set_avatar(QByteArray data)
{
    client_->set_avatar(std::string(data.constData(), data.size()),
                        deliver([this](auto result) { emit avatar_update_finished(error_text(result)); }));
}

void client_bridge::clear_avatar()
{
    client_->clear_avatar(deliver([this](auto result) { emit avatar_update_finished(error_text(result)); }));
}
