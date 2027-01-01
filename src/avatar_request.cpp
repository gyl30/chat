#include <charconv>
#include <cstdint>
#include <string>
#include <vector>

#include <openssl/rand.h>
#include <chat/avatar.hpp>
#include <chat/detail/base64.hpp>
#include <simdjson.h>

#include "chat_session.hpp"
#include "avatar_image.hpp"
#include "bot_store.hpp"
#include "database.hpp"
#include "user_store.hpp"
#include "conversation_store.hpp"
#include "json_codec.hpp"

boost::capy::task<simdjson::error_code> chat_session::handle_avatar(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (request.method == "upload_avatar_chunk" || request.method == "cancel_avatar_upload")
    {
        co_return update_avatar_upload(document, request, response);
    }

    auto const clearing = request.method == "clear_avatar";
    std::int64_t group = 0, bot = 0;
    std::string content;

    if (clearing)
    {
        struct clear_params
        {
            std::optional<std::int64_t> conversation, bot_id;
        };
        clear_params params;
        if (json_codec::read(document, params) || !document.at_end() || params.conversation.value_or(1) <= 0 || params.bot_id.value_or(1) <= 0 || (params.conversation && params.bot_id))
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        group = params.conversation.value_or(0);
        bot = params.bot_id.value_or(0);
        if (avatar_upload_ && group == avatar_upload_->group && bot == avatar_upload_->bot)
        {
            avatar_upload_.reset();
        }
    }
    else
    {
        struct finish_avatar_params
        {
            std::int64_t upload = 0;
        };
        finish_avatar_params params;
        if (json_codec::read(document, params) || !document.at_end() || params.upload <= 0)
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        if (!avatar_upload_ || avatar_upload_->id != params.upload ||
            avatar_upload_->content.size() != static_cast<std::size_t>(avatar_upload_->size))
        {
            co_return serialize_json_rpc_error(
                chat::rpc_error::kAvatarUploadUnavailable, "Avatar upload unavailable or incomplete", std::move(request.id), response);
        }
        group = avatar_upload_->group;
        bot = avatar_upload_->bot;
        content = std::move(avatar_upload_->content);
        avatar_upload_.reset();
        if (!valid_avatar_png(content))
        {
            co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
    }
    auto changed =
        co_await run_db([&, user = *user_id_](sqlite_database& db) { return write_avatar(db, user, group, clearing ? "" : "image/png", content, bot); });
    if (!changed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*changed)
    {
        if (bot)
            co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Bot permission denied", std::move(request.id), response);
        co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Group unavailable", std::move(request.id), response);
    }
    auto const& change = **changed;
    struct avatar_result
    {
        std::int64_t avatar_revision = 0;
        bool has_avatar = false;
    };
    if (group && change.changed)
    {
        co_await publish_conversation_changed(group);
    }
    else if (!group && change.changed)
    {
        struct avatar_event
        {
            std::int64_t user = 0, avatar_revision = 0;
            bool has_avatar = false;
        };
        std::string notification;
        if (json_rpc_notification("avatar", avatar_event{bot ? bot : *user_id_, change.state.revision, change.state.present}).get(notification))
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!bot)
            publish_to_user(*user_id_, notification);
        auto recipients = co_await read_db([user = bot ? bot : *user_id_](sqlite_database& db) { return read_avatar_recipients(db, user); });
        if (recipients)
        {
            for (auto const peer : *recipients)
            {
                publish_to_user(peer, notification);
            }
        }
    }
    co_return serialize_json_rpc_value(avatar_result{change.state.revision, change.state.present}, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_begin_avatar_upload(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    struct begin_avatar_params
    {
        std::int64_t size = 0;
        std::optional<std::int64_t> conversation, bot_id;
    };
    begin_avatar_params params;
    if (json_codec::read(document, params) || !document.at_end() || params.conversation.value_or(1) <= 0 || params.bot_id.value_or(1) <= 0 || (params.conversation && params.bot_id) || params.size <= 0 ||
        params.size > static_cast<std::int64_t>(chat::kMaxAvatarSize))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    if (params.bot_id)
    {
        auto allowed = co_await read_db([&, user = *user_id_](sqlite_database& db){return owns_bot(db, user, *params.bot_id);});
        if (!allowed)
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        if (!*allowed)
            co_return serialize_json_rpc_error(chat::rpc_error::kPermissionDenied, "Bot permission denied", std::move(request.id), response);
    }
    if (params.conversation)
    {
        auto role = co_await read_db([&, user = *user_id_](sqlite_database& db) { return read_group_role(db, *params.conversation, user); });
        if (!role)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!*role || **role == chat::member_role::kMember)
        {
            co_return serialize_json_rpc_error(chat::rpc_error::kConversationUnavailable, "Group unavailable", std::move(request.id), response);
        }
    }
    if (avatar_upload_)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kAvatarUploadUnavailable, "Avatar upload in progress", std::move(request.id), response);
    }
    std::uint64_t random = 0;
    if (RAND_bytes(reinterpret_cast<unsigned char*>(&random), sizeof(random)) != 1)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    auto const id = static_cast<std::int64_t>((random & 0x7fffffffffffffffULL) | 1);
    avatar_upload_.emplace(id, params.size, std::string{}, params.conversation.value_or(0), params.bot_id.value_or(0));
    co_return serialize_json_rpc_field("upload", id, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_get_avatar(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    if (!request.params.present || parser.iterate(request.params.json).get(document))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    co_return co_await get_avatar_chunk(document, request, response);
}

boost::capy::task<simdjson::error_code> chat_session::get_avatar_chunk(simdjson::ondemand::document& document,
                                                                       json_rpc_request& request,
                                                                       std::string& response)
{
    struct get_avatar_params
    {
        std::optional<std::int64_t> user, conversation;
        std::int64_t revision = -1;
        std::int64_t offset = -1;
    };
    get_avatar_params params;
    if (json_codec::read(document, params) || !document.at_end() || params.user.has_value() == params.conversation.has_value() ||
        params.user.value_or(1) <= 0 || params.conversation.value_or(1) <= 0 || params.revision < 0 || params.offset < 0 ||
        params.offset > static_cast<std::int64_t>(chat::kMaxAvatarSize))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto image = co_await read_db(
        [&, viewer = *user_id_](sqlite_database& db)
        { return read_avatar_chunk(db, params.user.value_or(0), params.conversation.value_or(0), viewer, params.revision, params.offset); });
    if (!image)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*image)
    {
        co_return serialize_json_rpc_error(chat::rpc_error::kAvatarUnavailable, "Avatar unavailable", std::move(request.id), response);
    }
    struct avatar_result
    {
        std::int64_t user, conversation, avatar_revision;
        bool has_avatar;
        std::int64_t offset, size;
        std::string media_type, data;
        bool has_more;
    };
    auto const& chunk = **image;
    avatar_result value{params.user.value_or(0),
                        params.conversation.value_or(0),
                        chunk.state.revision,
                        chunk.state.present,
                        chunk.offset,
                        chunk.size,
                        chunk.media_type,
                        chat::detail::encode_base64(chunk.bytes),
                        chunk.has_more};
    std::string payload;
    if (auto error = json_codec::to_string(value).get(payload))
    {
        co_return error;
    }
    co_return serialize_json_rpc_success(payload, std::move(request.id), response);
}

simdjson::error_code chat_session::update_avatar_upload(simdjson::ondemand::document& document, json_rpc_request& request, std::string& response)
{
    if (request.method == "upload_avatar_chunk")
    {
        struct avatar_chunk_params
        {
            std::int64_t upload = 0;
            std::int64_t offset = -1;
            std::string data;
        };
        avatar_chunk_params params;
        if (json_codec::read(document, params) || !document.at_end() || params.upload <= 0 || params.offset < 0 || params.data.empty() ||
            params.data.size() > 4 * ((chat::kAvatarChunkSize + 2) / 3))
        {
            return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        if (!avatar_upload_ || avatar_upload_->id != params.upload)
        {
            return serialize_json_rpc_error(chat::rpc_error::kAvatarUploadUnavailable, "Avatar upload unavailable", std::move(request.id), response);
        }
        auto bytes = chat::detail::decode_base64(params.data);
        if (!bytes || bytes->empty() || bytes->size() > chat::kAvatarChunkSize ||
            params.offset != static_cast<std::int64_t>(avatar_upload_->content.size()) ||
            avatar_upload_->content.size() + bytes->size() > static_cast<std::size_t>(avatar_upload_->size))
        {
            return serialize_json_rpc_invalid_params(std::move(request.id), response);
        }
        avatar_upload_->content.append(*bytes);
        return serialize_json_rpc_field("offset", avatar_upload_->content.size(), std::move(request.id), response);
    }
    struct cancel_avatar_params
    {
        std::int64_t upload = 0;
    };
    cancel_avatar_params params;
    if (json_codec::read(document, params) || !document.at_end() || params.upload <= 0)
    {
        return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    auto const cancelled = avatar_upload_ && avatar_upload_->id == params.upload;
    if (cancelled)
    {
        avatar_upload_.reset();
    }
    return serialize_json_rpc_field("cancelled", cancelled, std::move(request.id), response);
}
