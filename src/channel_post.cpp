#include "channel_post.hpp"

#include <algorithm>
#include <charconv>
#include <format>
#include <semaphore>
#include <boost/corosio/delay.hpp>
#include <boost/http/field.hpp>
#include <boost/http/method.hpp>
#include <boost/algorithm/string/predicate.hpp>
#include <openssl/rand.h>

#include "bot_store.hpp"
#include "publish_body.hpp"
#include "chat_session.hpp"
#include "attachment_io.hpp"
#include "s3_objects.hpp"

namespace
{
using request_gate = std::counting_semaphore<128>;
request_gate requests(8);
request_gate uploads(2);
request_gate polls(128);

struct permit
{
    request_gate* gate;
    explicit permit(request_gate& limit) : gate(limit.try_acquire() ? &limit : nullptr) {}
    permit(permit const&) = delete;
    permit& operator=(permit const&) = delete;
    ~permit()
    {
        if (gate)
            gate->release();
    }
};

int authorize(boost::http::route_params const& request, std::string& digest)
{
    auto const& req = request.req;
    if (req.count("Authorization") != 1)
        return 401;
    auto bearer = std::string_view(req.at("Authorization"));
    if (!boost::istarts_with(bearer, "Bearer "))
        return 401;
    auto token = bearer.substr(7);
    if (!token.starts_with("chat_pub_") || !valid_login_token(token.substr(9)))
        return 401;
    digest = login_digest(token);
    return 0;
}

bool parse_number(std::string_view text, std::int64_t& number)
{
    if (text.empty() || text.front() == '-')
        return false;
    auto const end = text.data() + text.size();
    auto parsed = std::from_chars(text.data(), end, number);
    return parsed.ptr == end && parsed.ec == std::errc{} && number >= 0;
}

int headers(boost::http::route_params& request, channel_post& post)
{
    auto const& req = request.req;
    std::string_view path(request.url.encoded_path());
    if (req.method() != boost::http::method::post)
        return 404;
    if (path == "/api/v1/bot/sendMessage")
        post.target = publish_target::kMessage;
    else if (path == "/api/v1/bot/sendPhoto")
        post.target = publish_target::kPhoto;
    else if (path == "/api/v1/bot/sendDocument")
        post.target = publish_target::kDocument;
    else if (path == "/api/v1/bot/editMessage")
        post.target = publish_target::kEdit;
    else if (path == "/api/v1/bot/setAgentState")
        post.target = publish_target::kAgentState;
    else if (path == "/api/v1/bot/sendChatAction")
        post.target = publish_target::kTyping;
    else
    {
        constexpr std::string_view kPrefix = "/api/v1/channels/", kSuffix = "/messages";
        if (!path.starts_with(kPrefix) || !path.ends_with(kSuffix) || path.size() <= kPrefix.size() + kSuffix.size())
            return 404;
        path = path.substr(kPrefix.size(), path.size() - kPrefix.size() - kSuffix.size());
        if (!parse_number(path, post.conversation) || !post.conversation)
            return 400;
    }
    if (req.count("X-Chat-Conversation"))
    {
        if (post.target == publish_target::kChannel || post.target == publish_target::kAgentState || req.count("X-Chat-Conversation") != 1 ||
            !parse_number(req.at("X-Chat-Conversation"), post.conversation) || !post.conversation)
            return 400;
    }
    if (auto status = authorize(request, post.digest))
        return status;
    if (req.count("Idempotency-Key"))
    {
        if (req.count("Idempotency-Key") != 1)
            return 400;
        post.request_id = std::string_view(req.at("Idempotency-Key"));
        if (post.request_id.empty() || post.request_id.size() > 128 ||
            !std::ranges::all_of(post.request_id, [](unsigned char c) { return c >= 33 && c <= 126; }))
            return 400;
    }
    if (RAND_bytes(reinterpret_cast<unsigned char*>(&post.client_id), sizeof(post.client_id)) != 1)
        return 503;
    post.client_id &= INT64_MAX;
    return post.client_id ? 0 : 503;
}

boost::capy::task<bool> transfer(database& db, s3_objects& objects, channel_post& post, multipart_upload& upload, std::FILE* source)
{
    auto multipart = co_await objects.initiate(upload);
    if (!multipart)
        co_return false;
    upload.multipart = std::move(*multipart);
    auto stored = co_await db.run([&](sqlite_database& sql) { return save_multipart_id(sql, upload.id, upload.multipart); });
    if (!stored || !*stored)
        co_return false;
    for (auto& part : upload.parts)
    {
        auto auth = co_await db.read([&](sqlite_database& sql) { return check_publication(sql, post); });
        if (!auth || auth->status)
            co_return false;
        std::string data(static_cast<std::size_t>(part.length), '\0');
        if (std::fread(data.data(), 1, data.size(), source) != data.size())
            co_return false;
        auto sent = co_await objects.put_part(upload, part.number, std::move(data));
        if (!sent)
            co_return false;
        auto verified = co_await objects.uploaded_part(upload, part.number);
        if (!verified || !*verified || (**verified).first != part.length)
            co_return false;
        part.etag = std::move((**verified).second);
    }
    auto done = co_await objects.complete(upload);
    co_return done.has_value();
}

boost::capy::task<post_result> process(boost::http::route_params& request, database& db, s3_objects& objects, channel_post& post)
{
    if (auto status = headers(request, post))
        co_return post_result{status};
    auto check = [&](sqlite_database& sql) { return check_publication(sql, post); };
    auto auth = co_await db.read(check);
    if (!auth)
        co_return post_result{503};
    if (auth->status)
        co_return std::move(*auth);
    permit slot(requests);
    if (!slot.gate)
        co_return post_result{429};
    std::optional<permit> attachment;
    if (request.req.count("Content-Type") == 1 && boost::istarts_with(std::string_view(request.req.at("Content-Type")), "multipart/"))
    {
        attachment.emplace(uploads);
        if (!attachment->gate)
            co_return post_result{429};
    }
    post_file file(nullptr, std::fclose);
    if (auto status = co_await read_post_body(request, post, file))
        co_return post_result{status};
    if (post.target == publish_target::kAgentState)
    {
        auto result = co_await db.run([&](sqlite_database& sql) { return save_agent_state(sql, post); });
        co_return result.value_or(post_result{503});
    }
    if (post.typing)
    {
        auto event = co_await db.read(check);
        if (!event)
            co_return post_result{503};
        co_return std::move(*event);
    }
    std::optional<multipart_upload> upload;
    if (file)
    {
        auto ready = co_await db.read(check);
        if (!ready)
            co_return post_result{503};
        if (ready->status)
            co_return std::move(*ready);
        post.file.conversation = post.conversation;
        post.file.client_id = post.client_id;
        auto started = co_await db.run([&](sqlite_database& sql) { return begin_upload(sql, post.sender, "channel-publish", post.file); });
        if (!started || !*started)
            co_return post_result{503};
        upload = std::move(**started);
    }
    post_result result{503};
    if (!upload || (co_await transfer(db, objects, post, *upload, file.get())))
    {
        auto saved = co_await db.run([&](sqlite_database& sql) { return save_publication(sql, post, upload ? &*upload : nullptr); });
        if (saved)
            result = std::move(*saved);
    }
    if (upload && result.notification.json.empty())
    {
        auto halted = co_await db.run([&](sqlite_database& sql) { return halt_upload(sql, upload->id, upload_halt::kCancel); });
        if (halted && *halted)
            co_await discard_upload(db, objects, upload->id, upload->key, upload->multipart);
    }
    co_return result;
}

boost::capy::task<int> get_bot(boost::http::route_params& request, database& db, s3_objects& objects, std::string& body)
{
    if (request.req.count("X-Chat-Conversation"))
        co_return 400;
    auto const profile = request.url.encoded_path() == "/api/v1/bot/getMe";
    bot_query query;
    query.file = request.url.encoded_path() == "/api/v1/bot/getFile";
    query.extended = query.file;
    if (!profile && !query.file && request.url.encoded_path() != "/api/v1/bot/getUpdates")
        co_return 404;
    std::string digest;
    if (auto status = authorize(request, digest))
        co_return status;
    permit slot(polls);
    if (!slot.gate)
        co_return 429;
    std::optional<std::int64_t> timeout;
    for (auto const& param : request.url.encoded_params())
    {
        if (profile)
            break;
        if (!query.extended && param.key == "scope" && param.value == "all")
        {
            query.extended = true;
            continue;
        }
        std::int64_t value;
        if (!parse_number(param.value, value))
            co_return 400;
        if (query.file)
        {
            if (param.key != "message_id" || query.offset || !value)
                co_return 400;
            query.offset = value;
        }
        else if (param.key == "offset" && !query.offset)
            query.offset = value;
        else if (param.key == "timeout" && !timeout && value <= 30)
            timeout = value;
        else
            co_return 400;
    }
    if (query.file && !query.offset)
        co_return 400;
    if (!profile && !query.offset)
        query.offset = 0;
    auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(timeout.value_or(0));
    for (;;)
    {
        auto result = co_await db.read([&](sqlite_database& sql) { return read_bot(sql, digest, query); });
        if (!result)
            co_return 503;
        if (auto status = std::get_if<int>(&*result))
            co_return *status;
        if (auto me = std::get_if<bot_profile>(&*result))
            co_return json_codec::to_string(*me).get(body) ? 503 : 200;
        if (auto file = std::get_if<bot_file>(&*result))
        {
            auto url = objects.signed_url(file->key);
            if (!url)
                co_return 503;
            struct download
            {
                bool ok;
                std::string url;
                std::int64_t size;
                std::string checksum;
            };
            co_return json_codec::to_string(download{true, std::move(*url), file->size, file->checksum}).get(body) ? 503 : 200;
        }
        auto const& page = std::get<bot_updates>(*result);
        auto now = std::chrono::steady_clock::now();
        if (!page.items.empty() || now >= deadline)
        {
            body = R"({"ok":true,"updates":[)" + page.items + "]}";
            co_return 200;
        }
        auto [ec] = co_await boost::corosio::delay(std::min(deadline, now + std::chrono::milliseconds(500)) - now);
        if (ec)
            co_return 503;
    }
}

std::string_view reason(int status, bool bot, bool query)
{
    switch (status)
    {
    case 400:
        return query ? "invalid_query" : "invalid_message";
    case 401:
        return bot ? "invalid_bot_token" : "invalid_publish_key";
    case 403:
        return "bot_permission_denied";
    case 404:
        return bot ? "unknown_method" : "not_found";
    case 409:
        return "idempotency_conflict";
    case 413:
        return "too_large";
    case 415:
        return "unsupported_content_type";
    case 429:
        return "busy";
    default:
        return "publish_failed";
    }
}
}

boost::capy::task<void> handle_publish_request(boost::http::route_params& request, database& db, online_users& users, s3_objects& objects)
{
    channel_post post;
    std::string body;
    post_result result;
    auto const query = request.req.method() == boost::http::method::get;
    if (query)
        result.status = co_await get_bot(request, db, objects, body);
    else
        result = co_await process(request, db, objects, post);
    for (auto const& [user, omit_quote] : result.audience)
    {
        for (auto* session : users.sessions(user))
        {
            session->enqueue_message(omit_quote ? result.notification.quote.without_quote : result.notification.json, post.conversation,
                                     result.id);
        }
    }
    request.res.set_keep_alive(false);
    request.status(static_cast<boost::http::status>(result.status));
    request.res.set(boost::http::field::content_type, "application/json");
    auto const bot = request.url.encoded_path().starts_with("/api/v1/bot/");
    if (result.status != 200)
        body = std::format(R"({{"ok":false,"error":"{}"}})", reason(result.status, bot, query));
    else if (post.typing || post.target == publish_target::kAgentState)
        body = R"({"ok":true})";
    else if (body.empty())
        body = std::format(R"({{"ok":true,"{}":{},"message_id":{}}})", bot ? "conversation" : "channel_id", post.conversation, result.id);
    auto [ec] = co_await request.send(body);
    (void)ec;
}
