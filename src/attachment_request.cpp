#include "chat_session.hpp"
#include "attachment_access.hpp"
#include "attachment_io.hpp"
#include "conversation_store.hpp"
#include "database.hpp"
#include "diagnostic_log.hpp"
#include "s3_objects.hpp"
#include "timestamp.hpp"
#include "json_codec.hpp"
#include <chat/attachment.hpp>
#include <chat/error.hpp>
#include <algorithm>

namespace
{
struct begin_params
{
    std::int64_t conversation = 0, client_id = 0, size = -1;
    std::string filename, media_type, checksum;
};
struct task_params
{
    std::int64_t upload = 0;
};
struct confirm_params
{
    std::int64_t upload = 0;
    int number = 0;
    std::string etag;
};
struct get_params
{
    std::int64_t conversation = 0, message = 0;
    std::optional<std::int64_t> item;
};
struct grant
{
    std::int64_t upload, size, part_size, part_count, offset, length;
    int number;
    std::string url;
};
template <class... TArgs>
std::expected<bool, sqlite_error> write_one(sqlite_database& db, std::string_view sql, TArgs const&... args)
{
    if (auto e = db.exec(sql, args...); e)
    {
        return std::unexpected(e);
    }
    return db.changes() == 1;
}
std::expected<send_access, sqlite_error> active_upload(sqlite_database& db, multipart_upload const& upload, std::int64_t user)
{
    auto row = db.prepare("SELECT 1 FROM attachment_uploads WHERE id=? AND state='active' AND multipart=?", upload.id, upload.multipart);
    if (!row)
    {
        return std::unexpected(row.error());
    }
    auto found = row->step();
    if (!found)
    {
        return std::unexpected(found.error());
    }
    return *found ? can_send_to_conversation(db, upload.conversation, user) : std::expected<send_access, sqlite_error>(send_access::kUnavailable);
}

std::expected<send_access, sqlite_error> commit_part(
    sqlite_database& db, multipart_upload const& upload, std::int64_t user, attachment_part const& part, std::string_view etag)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto access = active_upload(db, upload, user);
    if (!access || *access != send_access::kAllowed)
    {
        return access;
    }
    auto written = write_one(db,
                             "UPDATE attachment_parts SET etag=?,confirmed_at=COALESCE(confirmed_at,?) "
                             "WHERE upload=? AND number=? AND (etag IS NULL OR etag=?)",
                             etag,
                             epoch_milliseconds(),
                             upload.id,
                             part.number,
                             etag);
    if (!written)
    {
        return std::unexpected(written.error());
    }
    if (!*written)
    {
        return send_access::kUnavailable;
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(error);
    }
    chat::diagnostics::log("layer=server event=part_commit user={} client_id={} upload={} part={} bytes={}",
                           user,
                           upload.client_id,
                           upload.id,
                           part.number,
                           part.length);
    return send_access::kAllowed;
}
}

boost::capy::task<simdjson::error_code> chat_session::download_attachment(simdjson::ondemand::document& doc,
                                                                          json_rpc_request& request,
                                                                          std::string& response)
{
    auto fail = [&](chat::rpc_error code, std::string_view msg) { return serialize_json_rpc_error(code, msg, std::move(request.id), response); };
    auto invalid = [&] { return serialize_json_rpc_invalid_params(std::move(request.id), response); };
    auto const user = *user_id_;
    get_params p;
    if (json_codec::read(doc, p) || !doc.at_end() || p.conversation <= 0 || p.message <= 0 || (p.item && (*p.item < 1 || *p.item > 50)))
    {
        co_return invalid();
    }
    auto lookup = [&](sqlite_database& db) { return find_attachment_object(db, user, p.conversation, p.message, p.item.value_or(0)); };
    auto a = co_await read_db(lookup);
    if (!a)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*a)
    {
        chat::diagnostics::log("layer=server event=attachment_access user={} conversation={} message_id={} item={} result=denied",
                               user,
                               p.conversation,
                               p.message,
                               p.item.value_or(0));
        co_return fail(chat::rpc_error::kMessageUnavailable, "Attachment unavailable");
    }
    auto url = objects_.signed_url((**a).key);
    if (!url)
    {
        chat::diagnostics::log("layer=server event=attachment_sign_failed result=download reason={}", url.error().reason);
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    auto still_available = co_await read_db(lookup);
    if (!still_available)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*still_available)
    {
        co_return fail(chat::rpc_error::kMessageUnavailable, "Attachment unavailable");
    }
    chat::diagnostics::log("layer=server event=attachment_access user={} conversation={} message_id={} item={} result=granted bytes={}",
                           user,
                           p.conversation,
                           p.message,
                           p.item.value_or(0),
                           (**a).size);
    struct download
    {
        std::string url, checksum;
        std::int64_t size;
    };
    co_return serialize_json_rpc_value(download{*url, (**a).checksum, (**a).size}, std::move(request.id), response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_attachment(json_rpc_request& request, std::string& response)
{
    auto fail = [&](chat::rpc_error code, std::string_view msg) { return serialize_json_rpc_error(code, msg, std::move(request.id), response); };
    auto invalid = [&] { return serialize_json_rpc_invalid_params(std::move(request.id), response); };
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document doc;
    if (!request.params.present || parser.iterate(request.params.json).get(doc))
    {
        co_return invalid();
    }
    auto const user = *user_id_;
    if (device_.empty())
    {
        co_return fail(chat::rpc_error::kDeviceAuthenticationRequired, "Device authentication required");
    }
    upload_lookup task;
    confirm_params confirmation;
    bool const begin = request.method == "begin_attachment", confirm = request.method == "confirm_attachment";
    if (begin)
    {
        begin_params p;
        if (json_codec::read(doc, p) || !doc.at_end() || p.conversation <= 0 || p.client_id <= 0 || p.size < 0 || p.size > chat::kMaxAttachmentSize ||
            p.filename.empty() || p.filename.size() > 255 || p.filename.find_first_of("/\\") != std::string::npos ||
            std::ranges::any_of(p.filename, [](unsigned char c) { return c < 32 || c == 127; }) ||
            (p.media_type != "application/octet-stream" && p.media_type != "image/png" && p.media_type != "image/jpeg") || p.checksum.size() != 64 ||
            p.checksum.find_first_not_of("0123456789abcdef") != std::string::npos)
        {
            co_return invalid();
        }
        auto sent = co_await find_sent_message(p.client_id);
        if (!sent)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (*sent)
        {
            if ((**sent).conversation != p.conversation || (!(**sent).deleted && !(**sent).attachment))
            {
                co_return invalid();
            }
            if (!(**sent).member)
            {
                co_return fail(chat::rpc_error::kConversationUnavailable, "Conversation unavailable");
            }
            co_return serialize_json_rpc_success("{\"message\":" + (**sent).json + "}", std::move(request.id), response);
        }
        auto access = co_await read_db([&](sqlite_database& db) { return can_send_to_conversation(db, p.conversation, user); });
        if (!access)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (*access != send_access::kAllowed)
        {
            co_return *access == send_access::kMuted ? fail(chat::rpc_error::kGroupSpeechMuted, "Group speech is muted")
                                                     : fail(chat::rpc_error::kConversationUnavailable, "Conversation unavailable");
        }
        upload_description input{p.conversation, p.client_id, p.size, p.filename, p.media_type, p.checksum};
        task = co_await run_db([&](sqlite_database& db) { return begin_upload(db, user, device_, input); });
    }
    else
    {
        task_params p;
        if (confirm)
        {
            if (json_codec::read(doc, confirmation) || !doc.at_end() || confirmation.number <= 0 || confirmation.etag.empty() ||
                confirmation.etag.size() > 128)
            {
                co_return invalid();
            }
            p.upload = confirmation.upload;
        }
        else if (json_codec::read(doc, p) || !doc.at_end())
        {
            co_return invalid();
        }
        if (p.upload <= 0)
        {
            co_return invalid();
        }
        task = co_await read_db([&](sqlite_database& db) { return read_upload(db, user, device_, p.upload); });
        if (task && !*task && (request.method == "resume_attachment" || request.method == "query_attachment"))
        {
            auto sent = co_await find_sent_message(p.upload);
            if (!sent)
            {
                co_return serialize_json_rpc_server_error(std::move(request.id), response);
            }
            if (*sent && (**sent).member && ((**sent).attachment || (**sent).deleted))
            {
                co_return serialize_json_rpc_success("{\"message\":" + (**sent).json + "}", std::move(request.id), response);
            }
        }
    }
    if (!task)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*task)
    {
        co_return fail(chat::rpc_error::kUploadUnavailable, "Upload unavailable");
    }
    auto& t = **task;
    chat::diagnostics::log("layer=server event=attachment_task user={} conversation={} client_id={} upload={} method={}",
                           user,
                           t.conversation,
                           t.client_id,
                           t.id,
                           request.method);
    bool const cancel = request.method == "cancel_attachment", pause = request.method == "pause_attachment";
    if (cancel || pause)
    {
        auto saved = co_await run_db(
            [&](sqlite_database& db)
            {
                return write_one(db,
                                 "UPDATE attachment_uploads SET state=?,touched=? WHERE id=? AND state<>'discarding'",
                                 cancel ? "discarding" : "paused",
                                 epoch_milliseconds(),
                                 t.id);
            });
        if (!saved)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        if (!*saved)
        {
            co_return fail(chat::rpc_error::kUploadUnavailable, "Upload unavailable");
        }
        if (cancel && !(co_await discard_upload(database_, objects_, t.id, t.key, t.multipart)))
        {
            co_return fail(chat::rpc_error::kServerError, "Abort pending");
        }
        co_return serialize_json_rpc_success(cancel ? "{\"cancelled\":true}" : "{\"paused\":true}", std::move(request.id), response);
    }
    auto allowed = co_await read_db([&](sqlite_database& db) { return can_send_to_conversation(db, t.conversation, user); });
    if (!allowed)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (*allowed != send_access::kAllowed)
    {
        co_return *allowed == send_access::kMuted ? fail(chat::rpc_error::kGroupSpeechMuted, "Group speech is muted")
                                                  : fail(chat::rpc_error::kConversationUnavailable, "Conversation unavailable");
    }
    co_return co_await grant_attachment_part(t, confirmation.number, confirmation.etag, request, response);
}

boost::capy::task<simdjson::error_code> chat_session::handle_get_attachment(json_rpc_request& request, std::string& response)
{
    simdjson::ondemand::parser parser;
    simdjson::ondemand::document doc;
    if (!request.params.present || parser.iterate(request.params.json).get(doc))
    {
        co_return serialize_json_rpc_invalid_params(std::move(request.id), response);
    }
    co_return co_await download_attachment(doc, request, response);
}

boost::capy::task<simdjson::error_code> chat_session::grant_attachment_part(
    multipart_upload& t, int number, std::string_view etag, json_rpc_request& request, std::string& response)
{
    auto fail = [&](chat::rpc_error code, std::string_view msg) { return serialize_json_rpc_error(code, msg, std::move(request.id), response); };
    auto invalid = [&] { return serialize_json_rpc_invalid_params(std::move(request.id), response); };
    bool const confirm = number > 0;
    if (confirm && t.state != "active")
    {
        co_return fail(chat::rpc_error::kUploadUnavailable, "Upload paused");
    }
    auto part = std::ranges::find(t.parts, std::string{}, &attachment_part::etag);
    if (request.method == "query_attachment")
    {
        struct status
        {
            std::string state;
            std::int64_t confirmed, size;
        };
        co_return serialize_json_rpc_value(status{t.state, part == t.parts.end() ? t.size : part->offset, t.size}, std::move(request.id), response);
    }
    const auto user = *user_id_;
    auto refused = [&](std::expected<send_access, sqlite_error> const& access)
    {
        if (!access)
        {
            return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        return *access == send_access::kMuted ? fail(chat::rpc_error::kGroupSpeechMuted, "Group speech is muted")
                                              : fail(chat::rpc_error::kUploadUnavailable, "Upload unavailable");
    };
    const auto touch_sql = request.method == "resume_attachment"
                               ? "UPDATE attachment_uploads SET touched=?,state='active' WHERE id=? AND state IN ('active','paused')"
                               : "UPDATE attachment_uploads SET touched=? WHERE id=? AND state='active'";
    auto touch = co_await run_db([&](sqlite_database& db) { return write_one(db, touch_sql, epoch_milliseconds(), t.id); });
    if (!touch)
    {
        co_return serialize_json_rpc_server_error(std::move(request.id), response);
    }
    if (!*touch)
    {
        co_return fail(chat::rpc_error::kUploadUnavailable, "Upload unavailable");
    }
    if (t.multipart.empty())
    {
        auto id = co_await objects_.initiate(t);
        if (!id)
        {
            co_return fail(chat::rpc_error::kServerError, "Could not initiate multipart upload");
        }
        auto saved = co_await run_db(
            [&](sqlite_database& db)
            { return write_one(db, "UPDATE attachment_uploads SET multipart=? WHERE id=? AND multipart='' AND state='active'", *id, t.id); });
        if (!saved || !*saved)
        {
            auto discarded = co_await run_db(
                [&](sqlite_database& db)
                {
                    auto current = db.prepare("SELECT 1 FROM attachment_uploads WHERE id=? AND state<>'discarding'", t.id);
                    if (!current)
                    {
                        return std::expected<bool, sqlite_error>(std::unexpected(current.error()));
                    }
                    return current->step();
                });
            if (discarded && !*discarded)
            {
                co_await objects_.abort(t.key, *id);
            }
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        t.multipart = std::move(*id);
    }
    if (confirm && (number > static_cast<int>(t.parts.size()) || (part != t.parts.end() && number > part->number)))
    {
        co_return invalid();
    }
    if (confirm && (part == t.parts.end() || number < part->number) && t.parts[number - 1].etag != etag)
    {
        co_return invalid();
    }
    if (part != t.parts.end() && (!confirm || number == part->number))
    {
        auto stored = co_await objects_.uploaded_part(t, part->number);
        if (!stored)
        {
            chat::diagnostics::log("layer=server event=attachment_part_lookup_failed upload={} http_status={} reason={}",
                                   t.id,
                                   stored.error().status,
                                   stored.error().reason);
            co_return fail(chat::rpc_error::kServerError, "Could not list multipart parts");
        }
        bool const matches = *stored && (**stored).first == part->length && !(**stored).second.empty();
        if (confirm && (!matches || etag != (**stored).second))
        {
            co_return fail(chat::rpc_error::kUploadUnavailable, "Part size or ETag mismatch");
        }
        if (matches)
        {
            auto saved = co_await run_db([&](sqlite_database& db) { return commit_part(db, t, user, *part, (**stored).second); });
            if (!saved || *saved != send_access::kAllowed)
            {
                co_return refused(saved);
            }
            ++part;
        }
    }
    grant g{t.client_id, t.size, t.part_size, static_cast<std::int64_t>(t.parts.size()), t.size, 0, 0, {}};
    if (part != t.parts.end())
    {
        auto url = objects_.signed_url(t.key, t.multipart, part->number);
        if (!url)
        {
            co_return serialize_json_rpc_server_error(std::move(request.id), response);
        }
        g.number = part->number;
        g.offset = part->offset;
        g.length = part->length;
        g.url = std::move(*url);
    }
    auto available = co_await read_db([&](sqlite_database& db) { return active_upload(db, t, user); });
    if (!available || *available != send_access::kAllowed)
    {
        co_return refused(available);
    }
    co_return serialize_json_rpc_value(g, std::move(request.id), response);
}
