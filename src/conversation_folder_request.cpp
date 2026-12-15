#include "chat_session.hpp"
#include "conversation_folder_store.hpp"

#include <functional>
#include <optional>

#include <chat/conversation.hpp>
#include <chat/text.hpp>

namespace
{
struct folder_params
{
    std::optional<std::int64_t> folder;
    std::optional<std::int64_t> conversation;
    std::optional<std::string> name;
    std::optional<bool> up;
};

using folder_change = std::function<std::expected<bool, sqlite_error>(sqlite_database&, std::int64_t)>;

std::optional<folder_change> parse_folder_change(std::string_view method, folder_params const& p)
{
    if (p.name && !chat::valid_group_name(*p.name, chat::kUngroupedFolder))
    {
        return std::nullopt;
    }
    if (method == "create_conversation_folder" && p.name && !p.folder && !p.conversation && !p.up)
    {
        return [name = *p.name](sqlite_database& db, std::int64_t user) { return create_conversation_folder(db, user, name); };
    }
    if (!p.folder || *p.folder < 0)
    {
        return std::nullopt;
    }
    auto const folder = *p.folder;
    if (method == "move_conversation_to_folder" && p.conversation && *p.conversation > 0 && !p.name && !p.up)
    {
        return [folder, conversation = *p.conversation](sqlite_database& db, std::int64_t user)
        { return move_conversation_to_folder(db, user, folder, conversation); };
    }
    if (folder == 0 || p.conversation)
    {
        return std::nullopt;
    }
    if (method == "rename_conversation_folder" && p.name && !p.up)
    {
        return [folder, name = *p.name](sqlite_database& db, std::int64_t user) { return rename_conversation_folder(db, user, folder, name); };
    }
    if (method == "delete_conversation_folder" && !p.name && !p.up)
    {
        return [folder](sqlite_database& db, std::int64_t user) { return delete_conversation_folder(db, user, folder); };
    }
    if (method == "reorder_conversation_folder" && p.up && !p.name)
    {
        return [folder, up = *p.up](sqlite_database& db, std::int64_t user) { return reorder_conversation_folder(db, user, folder, up); };
    }
    return std::nullopt;
}
}

boost::capy::task<simdjson::error_code> chat_session::handle_conversation_folder(json_rpc_request& request, std::string& response)
{
    folder_params p;
    if (!request.params.read(p))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto change = parse_folder_change(request.method, p);
    if (!change)
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto changed = co_await run_db([&, user = *user_id_](sqlite_database& db) { return (*change)(db, user); });
    if (!changed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*changed)
    {
        co_return serialize_json_rpc_error(
            chat::rpc_error::kConversationUnavailable, "Folder or conversation unavailable", std::move(request.id), response);
    }
    publish_personal_view({p.conversation.value_or(0), "folders"});
    co_return serialize_json_rpc_success(R"({"changed":true})", std::move(request.id), response);
}
