#ifndef CHAT_CLIENT_INCLUDE_CHAT_CLIENT_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_CLIENT_HPP

#include <cstdint>
#include <expected>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

#include "conversation.hpp"
#include "error.hpp"
#include "message.hpp"
#include "login_session.hpp"
#include "member.hpp"
#include "presence.hpp"
#include "typing.hpp"
#include "user.hpp"
#include "friendship.hpp"

namespace chat
{

struct authentication_result
{
    bool authenticated = false;
    std::int64_t user = 0;
    avatar_state avatar;
};

struct pending_attachment
{
    std::int64_t client_id, conversation, size, reply_to, confirmed;
    std::string path, filename;
    std::string caption{};
    std::optional<voice_info> voice{};
};

enum class outbox_state : std::uint8_t
{
    kQueued,
    kSending,
    kFailed,
};

struct compose_draft
{
    std::int64_t conversation;
    std::int64_t revision;
    std::int64_t reply;
    std::string text;
    text_options options{};
};

struct pending_text
{
    std::int64_t client_id, conversation, reply_to, created;
    std::string text;
    outbox_state state = outbox_state::kQueued;
    int rejection = 0;
    text_options options{};
};

template <class T>
using result_handler = std::function<void(std::expected<T, error>)>;

struct client_events
{
    std::function<void()> connected{};
    std::function<void()> disconnected{};
    std::function<void()> login_revoked{};
    std::function<void()> login_sessions_changed{};
    std::function<void()> contacts_changed{};
    std::function<void()> friendship_changed{};
    std::function<void(error const&)> error_reported{};
    std::function<void(pending_text)> outbox_changed{};
    std::function<void(compose_draft)> draft_changed{};
    std::function<void(message)> message_received{};
    std::function<void(message)> message_updated{};
    std::function<void(std::int64_t conversation, std::int64_t user, std::int64_t message)> messages_read{};
    std::function<void(conversation_view_event)> view_changed{};
    std::function<void(std::int64_t conversation, bool removed)> conversation_changed{};
    std::function<void(std::expected<conversation_update, error>)> conversations_changed{};
    std::function<void(presence)> presence_changed{};
    std::function<void(typing_event)> typing_changed{};
    std::function<void(std::int64_t user, avatar_state)> avatar_changed{};
    std::function<void(reaction_update)> reaction_changed{};
    std::function<void(poll_update)> poll_changed{};
    std::function<void(std::int64_t message)> bookmark_changed{};
    std::function<void(group_join_request_event)> join_request_changed{};
    std::function<void(std::int64_t user)> profile_changed{};
    std::function<void(block_update)> blocks_changed{};
};

struct history_query
{
    std::int64_t conversation = 0;
    std::optional<std::int64_t> before{};
    std::optional<std::int64_t> after{};
    std::optional<std::int64_t> around{};
    std::optional<std::int64_t> limit{};
    std::optional<std::string> query{};
    std::optional<message_category> category{};
    bool capture_unread = false;
    std::optional<std::int64_t> thread{};
};

struct history_position
{
    std::int64_t conversation = 0;
    std::int64_t message = 0;
    bool unread = false;
};

struct outgoing_text
{
    std::int64_t conversation = 0;
    std::string text{};
    std::int64_t reply_to = 0;
    std::int64_t client_id = 0;
    std::int64_t draft_revision = 0;
    text_options options{};
};

struct outgoing_file
{
    std::int64_t conversation = 0;
    std::string path{};
    std::int64_t reply_to = 0;
    std::int64_t client_id = 0;
    std::string caption{};
    std::optional<voice_info> voice{};
    std::function<void(std::int64_t, std::int64_t)> progress{};
};

class client
{
   public:
    explicit client(client_events events, std::string transfer_directory = {});
    ~client();

    client(client const&) = delete;
    client& operator=(client const&) = delete;
    client(client&&) = delete;
    client& operator=(client&&) = delete;

    static std::int64_t new_client_id();

    void connect(std::string url);
    void close(bool keep_local_account);

    void authenticate(
        std::string username, std::string password, std::string device_name, std::string client_type, result_handler<authentication_result> handler);
    void resume_session(std::string username, result_handler<authentication_result> handler);
    void open_saved_login(std::string url, std::string username, result_handler<std::int64_t> handler);
    void register_user(std::string username, std::string password, result_handler<std::int64_t> handler);
    void get_login_sessions(result_handler<std::vector<login_session>> handler);
    void revoke_login_session(std::int64_t session, result_handler<bool> handler);
    void revoke_other_login_sessions(result_handler<bool> handler);
    void logout_session(result_handler<bool> handler);
    void change_password(std::string current, std::string replacement, result_handler<bool> handler);
    void delete_account(std::string password, result_handler<void> handler);

    void sync_conversations();
    void open_direct_conversation(std::int64_t user, result_handler<std::int64_t> handler);
    void set_notification_level(std::int64_t conversation, notification_level level, std::int64_t until, result_handler<bool> handler);
    void mark_conversations_read(std::optional<std::int64_t> conversation, std::optional<std::int64_t> folder, result_handler<bool> handler);
    void mark_read(std::int64_t conversation, std::int64_t message, result_handler<std::int64_t> handler);
    void set_unread_mark(std::int64_t conversation, bool marked, result_handler<bool> handler);
    void set_conversation_pinned(std::int64_t conversation, bool pinned, result_handler<bool> handler);
    void clear_history(std::int64_t conversation, std::int64_t through, result_handler<std::int64_t> handler);
    void hide_conversation(std::int64_t conversation, result_handler<bool> handler);
    void create_conversation_folder(std::string name, result_handler<bool> handler);
    void rename_conversation_folder(std::int64_t folder, std::string name, result_handler<bool> handler);
    void delete_conversation_folder(std::int64_t folder, result_handler<bool> handler);
    void reorder_conversation_folder(std::int64_t folder, bool up, result_handler<bool> handler);
    void move_conversation_to_folder(std::int64_t conversation, std::int64_t folder, result_handler<bool> handler);
    void set_typing(std::int64_t conversation, bool typing, result_handler<bool> handler);

    void create_channel(std::string title, result_handler<std::int64_t> handler);
    void agent_inbox(result_handler<std::vector<agent_entry>> handler);
    void list_bots(result_handler<std::vector<bot_info>> handler);
    void create_bot(std::string name, std::string description, bool receive, bool upload, result_handler<bot_credentials> handler);
    void update_bot(bot_info bot, result_handler<bool> handler);
    void delete_bot(std::int64_t bot, result_handler<bool> handler);
    void list_bot_bindings(std::int64_t bot, result_handler<bot_bindings> handler);
    void set_bot_binding(std::int64_t bot, bot_binding binding, result_handler<bool> handler);
    void remove_bot_binding(std::int64_t bot, std::int64_t conversation, result_handler<bool> handler);
    void set_bot_avatar(std::int64_t bot, std::string data, result_handler<avatar_state> handler);
    void clear_bot_avatar(std::int64_t bot, result_handler<avatar_state> handler);
    void rotate_bot_token(std::int64_t bot, result_handler<bot_credentials> handler);
    void revoke_bot_token(std::int64_t bot, result_handler<bool> handler);
    void list_publish_keys(std::int64_t conversation, result_handler<publish_keys> handler);
    void create_publish_key(std::int64_t conversation, std::string name, result_handler<std::string> handler);
    void revoke_publish_key(std::int64_t conversation, std::int64_t key, result_handler<bool> handler);
    void list_channels(std::string query, std::optional<std::int64_t> before, result_handler<channels_result> handler);
    void subscribe_channel(std::int64_t conversation, result_handler<bool> handler);
    void unsubscribe_channel(std::int64_t conversation, result_handler<bool> handler);
    void delete_channel(std::int64_t conversation, result_handler<bool> handler);
    void create_group(std::string title, std::vector<std::int64_t> members, result_handler<std::int64_t> handler);
    void get_members(std::int64_t conversation, result_handler<std::vector<conversation_member>> handler);
    void set_group_admin(std::int64_t conversation, std::int64_t user, bool admin, result_handler<bool> handler);
    void transfer_group_owner(std::int64_t conversation, std::int64_t user, result_handler<bool> handler);
    void set_group_mute(std::int64_t conversation, bool muted, result_handler<bool> handler);
    void set_group_member_mute(std::int64_t conversation, std::int64_t user, std::int64_t seconds, result_handler<bool> handler);
    void dissolve_group(std::int64_t conversation, result_handler<bool> handler);
    void remove_group_member(std::int64_t conversation, std::int64_t user, result_handler<bool> handler);
    void rename_group(std::int64_t conversation, std::string title, result_handler<bool> handler);
    void set_group_description(std::int64_t conversation, std::string text, result_handler<bool> handler);
    void set_group_announcement(std::int64_t conversation, std::string text, result_handler<bool> handler);
    void manage_group(group_management request, result_handler<group_governance> handler);
    void get_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler);
    void create_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler);
    void revoke_group_invite(std::int64_t conversation, result_handler<std::optional<std::string>> handler);
    void join_group(std::string token, result_handler<group_join_result> handler);
    void set_group_join_approval(std::int64_t conversation, bool required, result_handler<bool> handler);
    void get_group_join_requests(std::int64_t conversation, std::optional<std::int64_t> before, result_handler<group_join_requests_result> handler);
    void respond_group_join_request(std::int64_t conversation, std::int64_t user, bool accept, result_handler<bool> handler);
    void invite_group_members(std::int64_t conversation, std::vector<std::int64_t> members, result_handler<bool> handler);
    void leave_group(std::int64_t conversation, result_handler<bool> handler);
    void pin_group_message(std::int64_t conversation, std::int64_t message, result_handler<bool> handler);
    void unpin_group_message(std::int64_t conversation, result_handler<bool> handler);

    void get_contacts(result_handler<contact_book> handler);
    void get_presence(result_handler<std::vector<presence>> handler);
    void search_users(std::string query, result_handler<std::vector<user>> handler);
    void get_user_profile(std::int64_t user, result_handler<user_profile> handler);
    void set_user_profile(std::string nickname, std::string signature, result_handler<bool> handler);
    void set_friend_remark(std::int64_t user, std::string remark, result_handler<bool> handler);
    void move_friend(std::int64_t user, std::string group, result_handler<bool> handler);
    void create_friend_group(std::string name, result_handler<bool> handler);
    void rename_friend_group(std::string group, std::string name, result_handler<bool> handler);
    void delete_friend_group(std::string group, result_handler<bool> handler);
    void get_friend_requests(result_handler<friend_requests_result> handler);
    void send_friend_request(std::int64_t user, result_handler<friendship_result> handler);
    void respond_friend_request(std::int64_t user, bool accept, result_handler<friendship_result> handler);
    void remove_contact(std::int64_t user, result_handler<bool> handler);
    void block_user(std::int64_t user, result_handler<bool> handler);
    void unblock_user(std::int64_t user, result_handler<bool> handler);
    void list_blocked_users(result_handler<std::vector<user>> handler);

    void get_messages(history_query query, result_handler<messages_result> handler);
    void open_messages(history_position position, result_handler<messages_result> handler);
    void refresh_messages(std::int64_t conversation, std::int64_t after, result_handler<messages_result> handler);
    void get_older_messages(std::int64_t conversation, std::int64_t before, result_handler<messages_result> handler);
    void search_all_messages(message_search_filter const& filter, std::optional<std::int64_t> before, result_handler<message_search_page> handler);
    void get_message_search_scopes(result_handler<std::vector<message_search_scope>> handler);
    void set_message_bookmark(std::int64_t message, bool bookmarked, result_handler<bookmark_state> handler);
    void get_message_bookmark(std::int64_t message, result_handler<bookmark_state> handler);
    void list_message_bookmarks(std::string query, std::optional<std::int64_t> before, result_handler<bookmark_page> handler);

    void send_message(outgoing_text text, result_handler<void> handler);
    void get_pending_texts(result_handler<std::vector<pending_text>> handler);
    void retry_text(std::int64_t client_id, result_handler<void> handler);
    void discard_text(std::int64_t client_id, result_handler<void> handler);
    void save_draft(std::int64_t user, compose_draft draft, result_handler<void> handler);
    void load_drafts(std::int64_t user, result_handler<std::vector<compose_draft>> handler);
    void edit_message(std::int64_t conversation, std::int64_t message_id, std::string text, result_handler<message> handler);
    void delete_message(std::int64_t conversation, std::int64_t message_id, result_handler<message> handler);
    void forward_message(std::int64_t conversation, std::int64_t source, std::int64_t client_id, result_handler<message> handler);
    void forward_bundle(std::int64_t conversation, std::vector<std::int64_t> messages, std::int64_t client_id, result_handler<message> handler);
    void get_forwarded_messages(std::int64_t conversation, std::int64_t message, std::int64_t after, result_handler<forwarded_page> handler);
    void set_message_reaction(std::int64_t conversation, std::int64_t message, std::string emoji, result_handler<reaction_update> handler);

    void create_poll(std::int64_t conversation,
                     std::string question,
                     std::vector<std::string> options,
                     poll_settings settings,
                     std::int64_t client_id,
                     result_handler<message> handler);
    void get_poll(std::int64_t conversation, std::int64_t message, result_handler<poll_state> handler);
    void vote_poll(std::int64_t conversation, std::int64_t message, std::int64_t choices, result_handler<poll_state> handler);
    void close_poll(std::int64_t conversation, std::int64_t message, result_handler<poll_state> handler);
    void get_poll_voters(
        std::int64_t conversation, std::int64_t message, std::int64_t choice, std::int64_t after, result_handler<poll_voters> handler);

    void send_attachment(outgoing_file file, result_handler<message> handler);
    void get_pending_attachments(result_handler<std::vector<pending_attachment>> handler);
    void interrupt_attachment(std::int64_t client_id, bool cancel, result_handler<bool> handler);
    void get_attachment(std::int64_t conversation,
                        std::int64_t message,
                        std::int64_t item,
                        std::string path,
                        download_options options,
                        result_handler<std::string> handler);

    void set_avatar(std::string data, result_handler<avatar_state> handler);
    void clear_avatar(result_handler<avatar_state> handler);
    void get_avatar(std::int64_t user, std::int64_t revision, result_handler<avatar> handler);
    void set_group_avatar(std::int64_t conversation, std::string data, result_handler<avatar_state> handler);
    void clear_group_avatar(std::int64_t conversation, result_handler<avatar_state> handler);
    void get_group_avatar(std::int64_t conversation, std::int64_t revision, result_handler<avatar> handler);

   private:
    struct impl;

    std::unique_ptr<impl> impl_;
};

}

#endif
