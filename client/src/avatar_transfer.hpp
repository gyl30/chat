#ifndef CHAT_CLIENT_SRC_AVATAR_TRANSFER_HPP
#define CHAT_CLIENT_SRC_AVATAR_TRANSFER_HPP

#include <cstdint>
#include <memory>
#include <optional>
#include <string>

#include <chat/avatar.hpp>
#include <chat/client.hpp>

#include "session_host.hpp"

namespace chat::detail
{
class avatar_transfer
{
   public:
    explicit avatar_transfer(session_host& host) : host_(host) {}

    void upload(std::string data, std::int64_t group, result_handler<avatar_state> handler, std::optional<std::int64_t> bot = {});
    void clear(std::int64_t group, result_handler<avatar_state> handler, std::optional<std::int64_t> bot = {});
    void download(std::int64_t user, std::int64_t group, std::int64_t revision, result_handler<avatar> handler);

   private:
    struct upload_job;
    struct download_job;

    void send_next_chunk(std::shared_ptr<upload_job> job);
    void fail_upload(std::shared_ptr<upload_job> const& job, error value);
    void request_next_chunk(std::shared_ptr<download_job> job);

    session_host& host_;
};
}

#endif
