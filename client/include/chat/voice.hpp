#ifndef CHAT_CLIENT_INCLUDE_CHAT_VOICE_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_VOICE_HPP

#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace chat
{

inline constexpr std::string_view kVoiceMediaType = "audio/mp4";
inline constexpr std::int64_t kMaxVoiceSize = INT64_C(8) * 1024 * 1024;
inline constexpr std::int64_t kMinVoiceDurationMs = 1000;
inline constexpr std::int64_t kMaxVoiceDurationMs = 600000;
inline constexpr std::size_t kMaxVoiceWaveformSamples = 64;

struct voice_info
{
    std::int64_t duration_ms = 0;
    std::string waveform;

    bool operator==(voice_info const&) const = default;
};

inline bool valid_voice(voice_info const& voice)
{
    auto const& w = voice.waveform;
    return voice.duration_ms >= 1 && voice.duration_ms <= kMaxVoiceDurationMs && w.size() >= 2 && w.size() <= 2 * kMaxVoiceWaveformSamples &&
           w.size() % 2 == 0 && w.find_first_not_of("0123456789abcdef") == std::string::npos;
}

inline std::int64_t voice_seconds(std::int64_t duration_ms) { return duration_ms < 1000 ? 1 : duration_ms / 1000; }

}

#endif
