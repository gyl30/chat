#ifndef CHAT_COMMON_DIAGNOSTIC_LOG_HPP
#define CHAT_COMMON_DIAGNOSTIC_LOG_HPP

#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <memory>
#include <string_view>
#include <utility>

#include <spdlog/details/os.h>
#include <spdlog/sinks/stdout_sinks.h>

namespace chat::diagnostics
{

inline bool enabled()
{
    static const bool requested = []
    {
        auto const* value = std::getenv("CHAT_DIAGNOSTICS");
        return value && std::string_view(value) == "1";
    }();
    return requested;
}

inline spdlog::logger& logger()
{
    static auto instance = []
    {
        auto sink = std::make_shared<spdlog::sinks::stderr_sink_mt>();
        auto result = spdlog::logger("chat-diagnostic", std::move(sink));
        result.set_pattern("[%Y-%m-%dT%H:%M:%S.%e%z] [chat-diagnostic] %v");
        return result;
    }();
    return instance;
}

inline void write(std::string_view event)
{
    static auto const started = std::chrono::steady_clock::now();
    static auto const start_ns = std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::system_clock::now().time_since_epoch());
    static std::atomic_uint64_t sequence{};
    auto const elapsed = std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - started);
    logger().info("pid={} start_ns={} seq={} elapsed_us={} {}", spdlog::details::os::pid(), start_ns.count(), ++sequence, elapsed.count(), event);
}

template <typename... TArgs>
void log(spdlog::format_string_t<TArgs...> format, TArgs&&... args)
{
    if (enabled())
    {
        write(fmt::format(format, std::forward<TArgs>(args)...));
    }
}

}

#endif
