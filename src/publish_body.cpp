#include <format>
#include <boost/capy/buffers.hpp>
#include "publish_body.hpp"
#include <array>
#include <charconv>
#include <chrono>
#include <openssl/evp.h>
#include <boost/corosio/timeout.hpp>
#include <boost/http/field.hpp>
#include <boost/algorithm/string/predicate.hpp>
#include <chat/text.hpp>
#include "login_session_store.hpp"

namespace
{
std::string_view trim(std::string_view s)
{
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t'))
        s.remove_prefix(1);
    while (!s.empty() && (s.back() == ' ' || s.back() == '\t'))
        s.remove_suffix(1);
    return s;
}

std::string_view part(std::string_view& line, char sep)
{
    auto n = line.find(sep);
    auto value = trim(line.substr(0, n));
    line = n == line.npos ? std::string_view{} : line.substr(n + 1);
    return value;
}

std::optional<std::string_view> parameter(std::string_view line, std::string_view key)
{
    std::optional<std::string_view> result;
    while (!line.empty())
    {
        auto name = part(line, '=');
        line = trim(line);
        std::string_view value;
        if (line.starts_with('"'))
        {
            line.remove_prefix(1);
            auto end = line.find('"');
            if (end == line.npos)
                return {};
            value = line.substr(0, end);
            line = trim(line.substr(end + 1));
            if (!line.empty() && !line.starts_with(';'))
                return {};
            if (!line.empty())
                line.remove_prefix(1);
        }
        else
            value = part(line, ';');
        if (boost::iequals(key, name))
        {
            if (result)
                return {};
            result = value;
        }
    }
    return result;
}

std::string hex_digest(std::array<unsigned char, 32> const& digest)
{
    std::string hex;
    for (auto c : digest)
    {
        hex += std::format("{:02x}", c);
    }
    return hex;
}

struct text_post
{
    static constexpr std::string_view kDefaultedFields[] = {"markdown"};
    std::string text;
    std::optional<std::int64_t> reply_to;
    bool markdown = false;
};

class multipart_reader
{
    enum class phase
    {
        kStart,
        kHeaders,
        kData,
        kEnd
    };
    phase phase_ = phase::kStart;
    std::string pending_ = "\r\n", boundary_, field_, value_;
    channel_post& post_;
    post_file& file_;
    std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)> hash_{EVP_MD_CTX_new(), EVP_MD_CTX_free};
    std::string prefix_;

    bool begin(std::string_view headers)
    {
        field_.clear();
        value_.clear();
        while (!headers.empty())
        {
            auto line = part(headers, '\n');
            if (line.ends_with('\r'))
                line.remove_suffix(1);
            auto key = part(line, ':');
            if (!boost::iequals(key, "Content-Disposition"))
                continue;
            if (!field_.empty() || !boost::iequals(part(line, ';'), "form-data"))
                return false;
            auto name = parameter(line, "name");
            if (!name)
                return false;
            field_ = *name;
            if (field_ == "file" || field_ == "image")
            {
                auto filename = parameter(line, "filename");
                if (file_ || !filename || !chat::valid_filename(*filename) || !simdjson::validate_utf8(*filename))
                    return false;
                post_.file.filename = *filename;
                post_.file.size = 0;
                file_.reset(std::tmpfile());
                if (!file_ || !hash_ || EVP_DigestInit_ex(hash_.get(), EVP_sha256(), nullptr) != 1)
                    return false;
            }
            else if (field_ != "caption" && field_ != "reply_to")
                return false;
        }
        return !field_.empty();
    }

    int append(std::string_view bytes)
    {
        if (field_ == "file" || field_ == "image")
        {
            if (post_.file.size + bytes.size() > UINT64_C(4294967296))
                return 413;
            if (prefix_.size() < 8)
                prefix_.append(bytes.substr(0, 8 - prefix_.size()));
            if (std::fwrite(bytes.data(), 1, bytes.size(), file_.get()) != bytes.size() ||
                EVP_DigestUpdate(hash_.get(), bytes.data(), bytes.size()) != 1)
                return 503;
            post_.file.size += bytes.size();
        }
        else
        {
            if (value_.size() + bytes.size() > 4096)
                return 413;
            value_.append(bytes);
        }
        return 0;
    }

    int finish_field()
    {
        if (field_ == "caption")
        {
            if (post_.caption || !simdjson::validate_utf8(value_) || !chat::valid_caption(value_))
                return 400;
            post_.caption = value_;
        }
        else if (field_ == "reply_to")
        {
            std::int64_t id = 0;
            auto end = value_.data() + value_.size();
            auto parsed = std::from_chars(value_.data(), end, id);
            if (post_.reply_to || parsed.ec != std::errc{} || parsed.ptr != end || id <= 0)
                return 400;
            post_.reply_to = id;
        }
        else
        {
            std::array<unsigned char, 32> digest{};
            if (EVP_DigestFinal_ex(hash_.get(), digest.data(), nullptr) != 1 || std::fseek(file_.get(), 0, SEEK_SET) != 0)
                return 503;
            post_.file.checksum = hex_digest(digest);
            if (field_ == "file")
                post_.file.media_type = "application/octet-stream";
            else if (prefix_.starts_with("\x89PNG\r\n\x1a\n"))
                post_.file.media_type = "image/png";
            else if (prefix_.starts_with("\xff\xd8\xff"))
                post_.file.media_type = "image/jpeg";
            else
                return 415;
        }
        return 0;
    }

  public:
    multipart_reader(std::string_view boundary, channel_post& post, post_file& file)
        : boundary_("\r\n--" + std::string(boundary)), post_(post), file_(file)
    {
    }
    int feed(std::string_view bytes)
    {
        pending_.append(bytes);
        for (;;)
        {
            if (phase_ == phase::kEnd)
                return pending_.size() > 2 ? 400 : 0;
            if (phase_ == phase::kHeaders)
            {
                auto end = pending_.find("\r\n\r\n");
                if (end == pending_.npos)
                    return pending_.size() > 8192 ? 400 : 0;
                if (end > 8192 || !begin(std::string_view(pending_).substr(0, end)))
                    return 400;
                pending_.erase(0, end + 4);
                phase_ = phase::kData;
            }
            if (pending_.size() < boundary_.size() + 2)
                return 0;
            auto pos = pending_.find(boundary_);
            if (phase_ == phase::kStart && pos != 0)
                return 400;
            if (pos == pending_.npos || pending_.size() - pos < boundary_.size() + 2)
            {
                auto n = pos == pending_.npos ? pending_.size() - boundary_.size() : pos;
                auto status = append(std::string_view(pending_).substr(0, n));
                pending_.erase(0, n);
                return status;
            }
            auto suffix = std::string_view(pending_).substr(pos + boundary_.size(), 2);
            bool last = suffix == "--";
            if (!last && suffix != "\r\n")
            {
                if (phase_ == phase::kStart)
                    return 400;
                if (auto status = append(std::string_view(pending_).substr(0, pos + 1)))
                    return status;
                pending_.erase(0, pos + 1);
                continue;
            }
            if (phase_ == phase::kData)
            {
                if (auto status = append(std::string_view(pending_).substr(0, pos)))
                    return status;
                if (auto status = finish_field())
                    return status;
            }
            pending_.erase(0, pos + boundary_.size() + 2);
            phase_ = last ? phase::kEnd : phase::kHeaders;
        }
    }
    bool done() const { return phase_ == phase::kEnd && file_ && (pending_.empty() || pending_ == "\r\n"); }
};
}

boost::capy::task<int> read_post_body(boost::http::route_params& request, channel_post& post, post_file& file)
{
    auto const& req = request.req;
    if (req.count(boost::http::field::content_type) != 1)
        co_return 415;
    auto type = std::string_view(req.at(boost::http::field::content_type));
    auto mime = part(type, ';');
    auto const multipart = boost::iequals(mime, "multipart/form-data");
    if (((post.target == publish_target::kEdit || post.target == publish_target::kTyping || post.target == publish_target::kAgentState) && !boost::iequals(mime, "application/json")) ||
        (post.target == publish_target::kMessage && multipart) ||
        ((post.target == publish_target::kDocument || post.target == publish_target::kPhoto) && !multipart))
        co_return 415;
    std::optional<multipart_reader> form;
    if (multipart)
    {
        auto boundary = parameter(type, "boundary");
        if (!boundary || boundary->empty() || boundary->size() > 70)
            co_return 400;
        form.emplace(*boundary, post, file);
    }
    else if (!boost::iequals(mime, "application/json") && !boost::iequals(mime, "text/plain"))
        co_return 415;
    auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(form ? 900 : 30);
    std::array<boost::capy::const_buffer, 16> buffers;
    std::string body;
    for (;;)
    {
        auto [ec, chunk] = co_await boost::corosio::timeout(request.req_body.pull(buffers), deadline);
        if (ec == boost::capy::error::eof)
            break;
        if (ec)
            co_return 400;
        if (chunk.empty())
            break;
        for (auto const& piece : chunk)
        {
            std::string_view bytes(static_cast<char const*>(piece.data()), piece.size());
            if (form)
            {
                if (auto status = form->feed(bytes))
                    co_return status;
            }
            else
            {
                if (body.size() + bytes.size() > 65536)
                    co_return 413;
                body.append(bytes);
            }
        }
        request.req_body.consume(boost::capy::buffer_size(chunk));
    }
    std::string canonical;
    if (form)
    {
        if (!form->done())
            co_return 400;
        auto const image = post.file.media_type.starts_with("image/");
        if ((post.target == publish_target::kDocument && image) || (post.target == publish_target::kPhoto && !image))
            co_return 415;
        canonical = post.file.media_type + '\0' + std::to_string(post.reply_to.value_or(0)) + '\0' + post.file.filename + '\0' +
                    post.file.checksum + '\0' + post.caption.value_or("");
    }
    else
    {
        if (post.target == publish_target::kAgentState)
        {
            struct entry
            {
                std::int64_t id;
                std::string session, phase;
            };
            struct snapshot
            {
                std::vector<entry> tasks;
            } state;
            json_rpc_params payload{true, std::move(body)};
            if (!payload.read(state) || json_codec::to_string(state.tasks).get(post.text))
                co_return 400;
            co_return 0;
        }
        if (post.target == publish_target::kTyping)
        {
            struct typing_post
            {
                bool typing;
            } action{};
            json_rpc_params payload{true, std::move(body)};
            if (!payload.read(action))
                co_return 400;
            post.typing = action.typing;
            co_return 0;
        }
        if (post.target == publish_target::kEdit)
        {
            struct edit_post
            {
                std::int64_t message_id;
                std::string text;
                std::optional<bool> markdown;
            } edit{};
            json_rpc_params payload{true, std::move(body)};
            if (!payload.read(edit) || edit.message_id <= 0)
                co_return 400;
            post.text = std::move(edit.text);
            post.edit_id = edit.message_id;
            post.edit_markdown = edit.markdown;
        }
        else if (boost::iequals(mime, "application/json"))
        {
            json_rpc_params payload{true, std::move(body)};
            text_post content{};
            if (!payload.read(content))
                co_return 400;
            post.text = std::move(content.text);
            post.markdown = content.markdown;
            post.reply_to = content.reply_to;
        }
        else
            post.text = std::move(body);
        if (!simdjson::validate_utf8(post.text) || chat::text_is_blank(post.text) || post.text.contains('\0') ||
            post.reply_to.value_or(1) <= 0)
            co_return 400;
        if (post.target == publish_target::kEdit)
            co_return 0;
        canonical = std::string(post.markdown ? "markdown" : "text") + '\0' + std::to_string(post.reply_to.value_or(0)) + '\0' + post.text;
    }
    post.fingerprint = login_digest(canonical);
    co_return 0;
}
