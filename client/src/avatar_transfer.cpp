#include "avatar_transfer.hpp"

#include <algorithm>
#include <string_view>

#include <chat/detail/base64.hpp>

namespace chat::detail
{
namespace
{
avatar_state read_avatar(dom::element response)
{
    avatar_state value;
    dom::object fields;
    if (!response.get(fields))
    {
        read_flat_avatar(fields, value);
    }
    return value;
}
}

struct avatar_transfer::upload_job
{
    std::int64_t upload = 0;
    std::string data;
    std::size_t offset = 0;
    result_handler<avatar_state> handler;
};

struct avatar_transfer::download_job
{
    avatar value;
    result_handler<avatar> handler;
};

void avatar_transfer::fail_upload(std::shared_ptr<upload_job> const& job, error value)
{
    if (job->upload > 0)
    {
        host_.send_request("cancel_avatar_upload", make_params("upload", job->upload), [](auto) {});
    }
    job->handler(std::unexpected(std::move(value)));
}

void avatar_transfer::send_next_chunk(std::shared_ptr<upload_job> job)
{
    if (job->offset == job->data.size())
    {
        host_.send_request("finish_avatar_upload",
                           make_params("upload", job->upload),
                           [this, job](auto response)
                           {
                               if (!response)
                               {
                                   fail_upload(job, std::move(response.error()));
                                   return;
                               }
                               job->handler(read_avatar(*response));
                           });
        return;
    }
    auto count = std::min(kAvatarChunkSize, job->data.size() - job->offset);
    host_.send_request(
        "upload_avatar_chunk",
        make_params("upload", job->upload, "offset", job->offset, "data", encode_base64(std::string_view(job->data).substr(job->offset, count))),
        [this, job, count](auto response)
        {
            if (!response)
            {
                fail_upload(job, std::move(response.error()));
                return;
            }
            job->offset += count;
            send_next_chunk(job);
        });
}

void avatar_transfer::upload(std::string data, std::int64_t group, result_handler<avatar_state> handler, std::optional<std::int64_t> bot)
{
    if (data.empty() || data.size() > kMaxAvatarSize)
    {
        handler(std::unexpected(make_error(error_kind::kProtocol, "Avatar size must be between 1 byte and 1 MiB")));
        return;
    }
    auto job = std::make_shared<upload_job>();
    job->data = std::move(data);
    job->handler = std::move(handler);
    request_params params = make_params("size", job->data.size());
    if (group)
    {
        params.add("conversation", group);
    }
    if (bot)
        params.add("bot_id", *bot);
    host_.send_request("begin_avatar_upload",
                       std::move(params),
                       [this, job](auto response)
                       {
                           if (!response)
                           {
                               fail_upload(job, std::move(response.error()));
                               return;
                           }
                           job->upload = integer_field(*response, "upload").value_or(0);
                           send_next_chunk(job);
                       });
}

void avatar_transfer::clear(std::int64_t group, result_handler<avatar_state> handler, std::optional<std::int64_t> bot)
{
    request_params params;
    if (group)
    {
        params.add("conversation", group);
    }
    if (bot)
        params.add("bot_id", *bot);
    host_.send_request("clear_avatar",
                       std::move(params),
                       [handler = std::move(handler)](auto response) mutable
                       {
                           if (!response)
                           {
                               handler(std::unexpected(std::move(response.error())));
                               return;
                           }
                           handler(read_avatar(*response));
                       });
}

void avatar_transfer::request_next_chunk(std::shared_ptr<download_job> job)
{
    host_.send_request("get_avatar",
                       make_params(job->value.conversation ? "conversation" : "user",
                                   job->value.conversation ? job->value.conversation : job->value.user,
                                   "revision",
                                   job->value.state.revision,
                                   "offset",
                                   job->value.data.size()),
                       [this, job](auto response)
                       {
                           if (!response)
                           {
                               job->handler(std::unexpected(std::move(response.error())));
                               return;
                           }
                           struct avatar_chunk
                           {
                               avatar_state avatar;
                               std::string data, media_type;
                               bool has_more = false;
                           };
                           avatar_chunk chunk;
                           read_payload(*response, chunk);
                           if (chunk.avatar.revision != job->value.state.revision || !chunk.avatar.present)
                           {
                               job->handler(avatar{job->value.user, job->value.conversation, chunk.avatar, {}, {}});
                               return;
                           }
                           job->value.state = chunk.avatar;
                           job->value.media_type = std::move(chunk.media_type);
                           job->value.data.append(decode_base64(chunk.data).value_or(std::string{}));
                           if (chunk.has_more)
                           {
                               request_next_chunk(job);
                           }
                           else
                           {
                               job->handler(std::move(job->value));
                           }
                       });
}

void avatar_transfer::download(std::int64_t user, std::int64_t group, std::int64_t revision, result_handler<avatar> handler)
{
    auto job = std::make_shared<download_job>();
    job->value.user = user;
    job->value.conversation = group;
    job->value.state.revision = revision;
    job->handler = std::move(handler);
    request_next_chunk(job);
}
}
