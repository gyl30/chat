#ifndef CHAT_CLIENT_INCLUDE_CHAT_TEXT_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_TEXT_HPP

#include <algorithm>
#include <cstddef>
#include <string>
#include <string_view>

#include <boost/locale/utf.hpp>

namespace chat
{

inline bool unicode_whitespace(char32_t value)
{
    return (value >= 0x0009 && value <= 0x000d) || value == 0x0020 || value == 0x0085 || value == 0x00a0 || value == 0x1680 ||
           (value >= 0x2000 && value <= 0x200a) || value == 0x2028 || value == 0x2029 || value == 0x202f || value == 0x205f || value == 0x3000;
}

inline bool text_is_blank(std::string_view text)
{
    auto current = text.begin();
    while (current != text.end())
    {
        if (!unicode_whitespace(boost::locale::utf::utf_traits<char>::decode(current, text.end())))
        {
            return false;
        }
    }
    return true;
}

inline bool directional_control(char32_t value)
{
    return value == 0x061c || (value >= 0x200e && value <= 0x200f) || (value >= 0x202a && value <= 0x202e) || (value >= 0x2066 && value <= 0x2069);
}

inline bool has_directional_control(std::string_view text)
{
    auto current = text.begin();
    while (current != text.end())
    {
        if (directional_control(boost::locale::utf::utf_traits<char>::decode(current, text.end())))
        {
            return true;
        }
    }
    return false;
}

inline std::string without_directional_controls(std::string_view text)
{
    std::string result;
    result.reserve(text.size());
    auto current = text.begin();
    while (current != text.end())
    {
        auto const start = current;
        if (!directional_control(boost::locale::utf::utf_traits<char>::decode(current, text.end())))
        {
            result.append(start, current);
        }
    }
    return result;
}

inline std::size_t code_point_count(std::string_view text)
{
    return static_cast<std::size_t>(std::ranges::count_if(text, [](unsigned char c) { return (c & 0xc0) != 0x80; }));
}

inline bool valid_short_text(std::string_view text, std::size_t max_code_points)
{
    return !text.contains('\0') && !text_is_blank(text) && code_point_count(text) <= max_code_points;
}

inline constexpr std::size_t kMaxCaptionLength = 1024;

inline bool valid_caption(std::string_view caption) { return valid_short_text(caption, kMaxCaptionLength); }

inline constexpr std::size_t kMaxPasswordBytes = 72;

inline bool valid_password(std::string_view password)
{
    return !password.empty() && password.size() <= kMaxPasswordBytes && !password.contains('\0');
}

inline constexpr std::size_t kMaxLabelLength = 32;
inline constexpr std::string_view kDefaultFriendGroup = "我的好友";
inline constexpr std::string_view kUngroupedFolder = "未分组";

inline bool valid_label(std::string_view label)
{
    return !label.contains('\0') && code_point_count(label) <= kMaxLabelLength && !has_directional_control(label);
}

inline bool valid_group_name(std::string_view name, std::string_view reserved)
{
    return !name.empty() && valid_short_text(name, kMaxLabelLength) && name != reserved && !has_directional_control(name);
}

inline bool valid_nickname(std::string_view nickname) { return !nickname.contains('\0') && !has_directional_control(nickname); }

inline constexpr std::size_t kMaxFilenameBytes = 255;

inline bool valid_filename(std::string_view filename)
{
    return !filename.empty() && filename.size() <= kMaxFilenameBytes && filename.find_first_of("/\\") == std::string_view::npos &&
           std::ranges::none_of(filename, [](unsigned char c) { return c < 32 || c == 127; }) && !has_directional_control(filename);
}

inline constexpr std::size_t kMaxGroupNoticeBytes = 4096;
inline constexpr std::size_t kMaxGroupDescriptionLength = 256;

inline bool valid_group_notice(std::string_view text, std::size_t max_code_points)
{
    return text.size() <= kMaxGroupNoticeBytes && !text.contains('\0') && code_point_count(text) <= max_code_points;
}

inline bool valid_username(std::string_view username)
{
    if (username.empty() || username.size() > 64)
    {
        return false;
    }
    bool visible = false;
    bool last_whitespace = false;
    auto current = username.begin();
    while (current != username.end())
    {
        auto const value = boost::locale::utf::utf_traits<char>::decode(current, username.end());
        if (value == boost::locale::utf::illegal || value == boost::locale::utf::incomplete || value <= 0x001f ||
            (value >= 0x007f && value <= 0x009f) || value == '@' || value == 0x2028 || value == 0x2029 || directional_control(value))
        {
            return false;
        }
        last_whitespace = unicode_whitespace(value);
        if (!visible && last_whitespace)
        {
            return false;
        }
        visible = visible || !last_whitespace;
    }
    return visible && !last_whitespace;
}

inline bool valid_group_title(std::string_view title)
{
    return title.size() <= 256 && title.find('\0') == std::string_view::npos && !text_is_blank(title) && !has_directional_control(title);
}

}

#endif
