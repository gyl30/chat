#ifndef CHAT_CLIENT_INCLUDE_CHAT_ATTACHMENT_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_ATTACHMENT_HPP

#include <atomic>
#include <cstddef>
#include <stop_token>
#include <functional>
#include <memory>
#include <cstdint>
#include <optional>
#include <string>

#include "voice.hpp"

namespace chat
{

inline constexpr std::int64_t kMaxAttachmentSize = INT64_C(4) * 1024 * 1024 * 1024;
inline constexpr std::int64_t kAttachmentPartSize = INT64_C(16) * 1024 * 1024;
inline constexpr std::int64_t kUploadRetentionSeconds = INT64_C(15) * 24 * 3600;
inline constexpr std::int64_t kMaxImagePreviewSize = INT64_C(10) * 1024 * 1024;

class download_control
{
   public:
    bool cancel() noexcept
    {
        auto expected = phase::kRunning;
        if (!phase_.compare_exchange_strong(expected, phase::kCancelled))
        {
            return false;
        }
        stop_.request_stop();
        return true;
    }
    bool cancelled() const noexcept { return phase_.load() == phase::kCancelled; }
    std::stop_token token() const noexcept { return stop_.get_token(); }
    bool begin_finalize() noexcept
    {
        auto expected = phase::kRunning;
        return phase_.compare_exchange_strong(expected, phase::kFinalizing);
    }

   private:
    enum class phase
    {
        kRunning,
        kCancelled,
        kFinalizing
    };
    std::atomic<phase> phase_{phase::kRunning};
    std::stop_source stop_;
};

struct download_options
{
    std::shared_ptr<download_control> control{};
    std::function<void(std::int64_t, std::int64_t)> progress{};
    std::int64_t limit = kMaxAttachmentSize;
    bool replace_existing = true;
};

struct attachment_info
{
    std::string filename;
    std::string media_type;
    std::int64_t size = 0;
    std::string object_key;
    std::optional<voice_info> voice{};
};

}

#endif
