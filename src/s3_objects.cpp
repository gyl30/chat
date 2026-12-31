#include "s3_objects.hpp"
#include "curl_handles.hpp"
#include "curl_transfers.hpp"
#include "s3_signer.hpp"
#include "s3_xml.hpp"
#include <chrono>
#include <spdlog/spdlog.h>
#include <boost/corosio/delay.hpp>

namespace
{
using chat::detail::add_header;
using chat::detail::curl_headers;
using chat::detail::make_curl;
using chat::detail::use_openssl_ca_file;
s3_error queue_error(curl_transfers::unavailable reason)
{
    return {0, reason == curl_transfers::unavailable::kFull ? "S3 transfer queue full" : "S3 transfers stopped"};
}

std::string_view s3_error_reason(std::string_view body)
{
    auto parsed = s3::read_multipart_xml(body);
    if (parsed && parsed->root == "Error")
    {
        for (std::string_view code : {"NoSuchBucket",
                                      "BucketAlreadyOwnedByYou",
                                      "BucketAlreadyExists",
                                      "AccessDenied",
                                      "InvalidAccessKeyId",
                                      "SignatureDoesNotMatch",
                                      "AuthorizationHeaderMalformed",
                                      "RequestTimeTooSkewed",
                                      "InvalidRequest",
                                      "InvalidArgument",
                                      "InternalError",
                                      "SlowDown",
                                      "ServiceUnavailable"})
        {
            if (parsed->error_code == code)
            {
                return code;
            }
        }
    }
    return "S3 request failed";
}
struct response
{
    std::string body, checksum;
    curl_off_t length = -1;
};

struct bucket_client
{
    s3_settings const& settings;
    curl_transfers& transfers;

    boost::capy::task<object_result<response>> request(
        std::string method, std::string key, s3::parameters params = {}, std::string body = {}, std::vector<std::string> fields = {}) const
    {
        curl_headers headers{nullptr, curl_slist_free_all};
        auto curl = make_curl();
        if (!curl)
        {
            co_return std::unexpected(s3_error{0, "S3 request setup failed"});
        }
        for (auto const& field : fields)
        {
            if (!add_header(headers, field))
            {
                co_return std::unexpected(s3_error{0, "S3 request setup failed"});
            }
        }
        response result;
        auto const query = s3::query(params);
        auto const url = s3::origin(settings) + s3::path(settings.bucket, key) + (query.empty() ? "" : "?" + query);
        auto const sig = "aws:amz:" + settings.region + ":s3";
        curl_easy_setopt(curl.get(), CURLOPT_URL, url.c_str());
        curl_easy_setopt(curl.get(), CURLOPT_NOSIGNAL, 1L);
        curl_easy_setopt(curl.get(), CURLOPT_PROXY, "");
        use_openssl_ca_file(curl.get());
        curl_easy_setopt(curl.get(), CURLOPT_CONNECTTIMEOUT, 4L);
        curl_easy_setopt(curl.get(), CURLOPT_TIMEOUT, 30L);
        curl_easy_setopt(curl.get(), CURLOPT_HTTP_VERSION, CURL_HTTP_VERSION_1_1);
        curl_easy_setopt(curl.get(), CURLOPT_AWS_SIGV4, sig.c_str());
        curl_easy_setopt(curl.get(), CURLOPT_USERNAME, settings.access_key.c_str());
        curl_easy_setopt(curl.get(), CURLOPT_PASSWORD, settings.secret_key.c_str());
        curl_easy_setopt(curl.get(), CURLOPT_HTTPHEADER, headers.get());
        curl_easy_setopt(curl.get(), CURLOPT_WRITEDATA, &result.body);
        curl_easy_setopt(
            curl.get(),
            CURLOPT_WRITEFUNCTION,
            +[](char* data, std::size_t size, std::size_t count, void* target) -> std::size_t
            {
                auto& buffer = *static_cast<std::string*>(target);
                auto const length = size * count;
                if (length > 2 * 1024 * 1024 - buffer.size())
                {
                    return CURL_WRITEFUNC_ERROR;
                }
                buffer.append(data, length);
                return length;
            });
        if (method == "HEAD")
        {
            curl_easy_setopt(curl.get(), CURLOPT_NOBODY, 1L);
        }
        else if (method == "POST" || method == "PUT")
        {
            curl_easy_setopt(curl.get(), CURLOPT_POSTFIELDS, body.empty() ? "" : body.data());
            curl_easy_setopt(curl.get(), CURLOPT_POSTFIELDSIZE_LARGE, static_cast<curl_off_t>(body.size()));
            if (method == "PUT")
            {
                curl_easy_setopt(curl.get(), CURLOPT_CUSTOMREQUEST, "PUT");
            }
        }
        else if (method == "DELETE")
        {
            curl_easy_setopt(curl.get(), CURLOPT_CUSTOMREQUEST, "DELETE");
        }
        auto performed = co_await transfers.run(curl.get());
        if (performed && *performed == CURLE_COULDNT_CONNECT && (method == "GET" || method == "HEAD"))
        {
            spdlog::warn("S3 {} connect failed; retrying once", method);
            co_await boost::corosio::delay(std::chrono::milliseconds{150});
            result.body.clear();
            performed = co_await transfers.run(curl.get());
        }
        if (!performed)
        {
            co_return std::unexpected(queue_error(performed.error()));
        }
        if (auto const rc = *performed; rc != CURLE_OK)
        {
            spdlog::warn("S3 {} failed: {}", method, curl_easy_strerror(rc));
            co_return std::unexpected(s3_error{0, curl_easy_strerror(rc)});
        }
        long status = 0;
        curl_easy_getinfo(curl.get(), CURLINFO_RESPONSE_CODE, &status);
        if (status < 200 || status >= 300)
        {
            co_return std::unexpected(s3_error{static_cast<int>(status), s3_error_reason(result.body)});
        }
        if (method == "HEAD")
        {
            curl_easy_getinfo(curl.get(), CURLINFO_CONTENT_LENGTH_DOWNLOAD_T, &result.length);
            curl_header* header = nullptr;
            if (curl_easy_header(curl.get(), "x-amz-meta-sha256", 0, CURLH_HEADER, -1, &header) == CURLHE_OK)
            {
                result.checksum = header->value;
            }
        }
        co_return result;
    }

    boost::capy::task<object_result<std::string>> find_multipart(std::string key) const
    {
        s3::parameters params{{"uploads", ""}, {"prefix", key}};
        for (;;)
        {
            auto r = co_await request("GET", "", params);
            if (!r)
            {
                co_return std::unexpected(r.error());
            }
            auto list = s3::read_multipart_xml(r->body);
            if (!list || list->root != "ListMultipartUploadsResult")
            {
                co_return std::unexpected(s3_error{0, "invalid S3 upload list"});
            }
            for (auto& [name, id] : list->uploads)
            {
                if (name == key && !id.empty())
                {
                    co_return std::move(id);
                }
            }
            if (!list->truncated)
            {
                co_return std::string{};
            }
            if (list->next_key.empty() || (params.size() == 4 && params[2].second == list->next_key && params[3].second == list->next_upload))
            {
                co_return std::unexpected(s3_error{0, "invalid S3 upload list markers"});
            }
            params.resize(2);
            params.emplace_back("key-marker", std::move(list->next_key));
            params.emplace_back("upload-id-marker", std::move(list->next_upload));
        }
    }
};
struct active_object_write
{
    std::unordered_map<std::string, std::size_t>& active;
    std::string const& key;

    active_object_write(std::unordered_map<std::string, std::size_t>& writes, std::string const& object_key) : active(writes), key(object_key)
    {
        ++active[key];
    }

    ~active_object_write()
    {
        auto entry = active.find(key);
        if (--entry->second == 0)
        {
            active.erase(entry);
        }
    }
};
}
s3_objects::s3_objects(s3_settings settings) : settings_(std::move(settings)) {}
boost::capy::task<object_result<bool>> s3_objects::ensure_bucket(bool allow_create, std::string referenced_object)
{
    bucket_client const client{settings_, transfers_};
    auto check = [&client]() -> boost::capy::task<object_result<void>>
    {
        auto response = co_await client.request("GET", "", {{"uploads", ""}, {"max-uploads", "1"}});
        if (!response)
        {
            co_return std::unexpected(response.error());
        }
        auto list = s3::read_multipart_xml(response->body);
        if (!list || list->root != "ListMultipartUploadsResult")
        {
            co_return std::unexpected(s3_error{0, "invalid S3 upload list"});
        }
        co_return object_result<void>{};
    };

    auto const existing = co_await check();
    if (existing)
    {
        if (!referenced_object.empty())
        {
            auto present = co_await client.request("HEAD", referenced_object);
            if (!present)
            {
                co_return std::unexpected(s3_error{present.error().status, "representative attachment unavailable"});
            }
        }
        co_return false;
    }
    if (!allow_create || existing.error().status != 404 || existing.error().reason != "NoSuchBucket")
    {
        co_return std::unexpected(existing.error());
    }

    std::string configuration;
    if (settings_.region != "us-east-1")
    {
        configuration = "<CreateBucketConfiguration xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><LocationConstraint>" +
                        s3::xml_text(settings_.region) + "</LocationConstraint></CreateBucketConfiguration>";
    }
    auto const created = co_await client.request("PUT", "", {}, configuration, {"Content-Type: application/xml"});
    if (!created && (created.error().status != 409 || created.error().reason != "BucketAlreadyOwnedByYou"))
    {
        co_return std::unexpected(created.error());
    }
    auto const ready = co_await check();
    if (!ready)
    {
        co_return std::unexpected(ready.error());
    }
    co_return created.has_value();
}

boost::capy::task<object_result<std::string>> s3_objects::initiate(multipart_upload const& task)
{
    if (writing(task.key))
    {
        co_return std::unexpected(s3_error{0, "S3 object initialization in progress"});
    }
    active_object_write const pending{active_writes_, task.key};
    bucket_client b(settings_, transfers_);
    auto existing = co_await b.find_multipart(task.key);
    if (!existing)
    {
        spdlog::warn("S3 ListMultipartUploads failed (HTTP {}): {}", existing.error().status, existing.error().reason);
        co_return existing;
    }
    if (!existing->empty())
    {
        co_return existing;
    }
    auto r = co_await b.request("POST", task.key, {{"uploads", ""}}, {}, {"Content-Type: " + task.media_type, "x-amz-meta-sha256: " + task.checksum});
    if (!r)
    {
        spdlog::warn("S3 CreateMultipartUpload failed (HTTP {}): {}", r.error().status, r.error().reason);
        co_return std::unexpected(r.error());
    }
    auto parsed = s3::read_multipart_xml(r->body);
    if (!parsed || parsed->root != "InitiateMultipartUploadResult" || parsed->upload_id.empty())
    {
        spdlog::warn("S3 CreateMultipartUpload returned an invalid result");
        co_return std::unexpected(s3_error{0, "invalid S3 initiation result"});
    }
    co_return std::move(parsed->upload_id);
}
object_result<std::string> s3_objects::signed_url(std::string const& key, std::string const& multipart, int part) const
{
    s3::parameters params;
    if (part)
    {
        params = {{"uploadId", multipart}, {"partNumber", std::to_string(part)}};
    }
    auto url = s3::presign(settings_, s3::path(settings_.bucket, key), part ? "PUT" : "GET", std::move(params), part ? 900 : 120, std::time(nullptr));
    if (url.empty())
    {
        return std::unexpected(s3_error{0, "could not sign URL"});
    }
    return url;
}
boost::capy::task<object_result<std::optional<std::pair<std::int64_t, std::string>>>> s3_objects::uploaded_part(multipart_upload const& task,
                                                                                                                int number)
{
    bucket_client b(settings_, transfers_);
    auto r =
        co_await b.request("GET", task.key, {{"uploadId", task.multipart}, {"part-number-marker", std::to_string(number - 1)}, {"max-parts", "1"}});
    if (!r)
    {
        co_return std::unexpected(r.error());
    }
    auto list = s3::read_multipart_xml(r->body);
    if (!list || list->root != "ListPartsResult")
    {
        co_return std::unexpected(s3_error{0, "invalid S3 part list"});
    }
    if (list->parts.empty() || list->parts.front().number != number)
    {
        co_return std::nullopt;
    }
    auto& p = list->parts.front();
    if (p.size < 0 || p.etag.empty())
    {
        co_return std::unexpected(s3_error{0, "invalid S3 part metadata"});
    }
    co_return std::pair{p.size, std::move(p.etag)};
}
boost::capy::task<object_result<void>> s3_objects::complete(multipart_upload const& task)
{
    active_object_write const pending{active_writes_, task.key};
    bucket_client b(settings_, transfers_);
    auto head = co_await b.request("HEAD", task.key);
    if (!head)
    {
        if (head.error().status != 404)
        {
            co_return std::unexpected(head.error());
        }
        std::string body = "<CompleteMultipartUpload>";
        for (auto const& p : task.parts)
        {
            body += "<Part><PartNumber>" + std::to_string(p.number) + "</PartNumber><ETag>\"" + s3::xml_text(p.etag) + "\"</ETag></Part>";
        }
        body += "</CompleteMultipartUpload>";
        auto done = co_await b.request("POST", task.key, {{"uploadId", task.multipart}}, std::move(body), {"Content-Type: application/xml"});
        if (!done)
        {
            co_return std::unexpected(done.error());
        }
        auto parsed = s3::read_multipart_xml(done->body);
        if (!parsed || parsed->root != "CompleteMultipartUploadResult")
        {
            co_return std::unexpected(s3_error{0, "multipart completion failed"});
        }
        head = co_await b.request("HEAD", task.key);
    }
    if (!head)
    {
        co_return std::unexpected(head.error());
    }
    if (head->length != task.size || head->checksum != task.checksum)
    {
        co_return std::unexpected(s3_error{0, "completed object metadata mismatch"});
    }
    co_return object_result<void>{};
}
boost::capy::task<object_result<void>> s3_objects::abort(std::string key, std::string multipart)
{
    bucket_client b(settings_, transfers_);
    if (multipart.empty())
    {
        auto id = co_await b.find_multipart(key);
        if (!id)
        {
            co_return std::unexpected(id.error());
        }
        multipart = std::move(*id);
    }
    if (!multipart.empty())
    {
        auto r = co_await b.request("DELETE", key, {{"uploadId", multipart}});
        if (!r && r.error().status != 404)
        {
            co_return std::unexpected(r.error());
        }
    }
    co_return object_result<void>{};
}
boost::capy::task<object_result<void>> s3_objects::remove(std::string key)
{
    bucket_client b(settings_, transfers_);
    auto r = co_await b.request("DELETE", key);
    if (!r)
    {
        co_return std::unexpected(r.error());
    }
    co_return object_result<void>{};
}

boost::capy::task<object_result<void>> s3_objects::put_part(multipart_upload const& task, int number, std::string data)
{
    bucket_client client(settings_, transfers_);
    s3::parameters params{{"uploadId", task.multipart}, {"partNumber", std::to_string(number)}};
    auto sent = co_await client.request("PUT", task.key, std::move(params), std::move(data), {"Content-Type: application/octet-stream"});
    if (!sent)
        co_return std::unexpected(sent.error());
    co_return object_result<void>{};
}
