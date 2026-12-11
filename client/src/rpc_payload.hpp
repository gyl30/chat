#ifndef CHAT_CLIENT_SRC_RPC_PAYLOAD_HPP
#define CHAT_CLIENT_SRC_RPC_PAYLOAD_HPP

#include <cstdint>
#include <expected>
#include <optional>
#include <ranges>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>

#include <boost/pfr.hpp>
#include <simdjson.h>

#include <chat/avatar.hpp>
#include <chat/error.hpp>
#include <chat/detail/websocket_limits.hpp>

namespace chat::detail
{
namespace dom = simdjson::dom;

using builder = simdjson::builder::string_builder;

class request_params
{
   public:
    template <class T>
    void add(std::string_view key, T const& value)
    {
        if (fields_.size() != 0)
        {
            fields_.append_comma();
        }
        fields_.escape_and_append_with_quotes(key);
        fields_.append_colon();
        append_value(value);
    }

    auto view() const { return fields_.view(); }

   private:
    template <class T>
    void append_value(T const& value)
    {
        if constexpr (std::is_convertible_v<T const&, std::string_view>)
        {
            fields_.escape_and_append_with_quotes(std::string_view(value));
        }
        else if constexpr (std::ranges::range<T>)
        {
            fields_.start_array();
            bool first = true;
            for (auto const& entry : value)
            {
                if (!first)
                {
                    fields_.append_comma();
                }
                first = false;
                append_value(entry);
            }
            fields_.end_array();
        }
        else if constexpr (std::is_aggregate_v<T>)
        {
            fields_.start_object();
            boost::pfr::for_each_field(value,
                                       [&](auto const& member, auto index)
                                       {
                                           if (index != 0)
                                           {
                                               fields_.append_comma();
                                           }
                                           fields_.escape_and_append_with_quotes(boost::pfr::get_name<decltype(index)::value, T>());
                                           fields_.append_colon();
                                           append_value(member);
                                       });
            fields_.end_object();
        }
        else
        {
            fields_.append(value);
        }
    }

    builder fields_;
};

template <auto TValue>
constexpr std::string_view enumerator_label()
{
    std::string_view const text = __PRETTY_FUNCTION__;
    auto const begin = text.find("TValue = ");
    if (begin == std::string_view::npos)
    {
        return {};
    }
    auto const value = text.substr(begin + 9, text.find_first_of("];", begin) - begin - 9);
    auto const name = value.substr(value.rfind(':') + 1);
    return !name.empty() && name.front() == 'k' ? name.substr(1) : std::string_view{};
}

template <class T, int TIndex>
constexpr std::string_view enumerator_label_at()
{
    return enumerator_label<static_cast<T>(TIndex)>();
}

template <class T>
bool read_enumerator(std::string_view name, T& result)
{
    bool found = false;
    [&]<int... TIndex>(std::integer_sequence<int, TIndex...>)
    {
        auto const match = [&](auto index)
        {
            constexpr auto kLabel = enumerator_label_at<T, decltype(index)::value>();
            if (found || kLabel.empty())
            {
                return;
            }
            std::string snake;
            for (char c : kLabel)
            {
                if (c >= 'A' && c <= 'Z')
                {
                    snake += snake.empty() ? "" : "_";
                    c = static_cast<char>(c - 'A' + 'a');
                }
                snake += c;
            }
            if (snake == name)
            {
                result = static_cast<T>(decltype(index)::value);
                found = true;
            }
        };
        (match(std::integral_constant<int, TIndex>{}), ...);
    }(std::make_integer_sequence<int, 16>{});
    return found;
}

inline void add_params(request_params&) {}

template <class T, class... TTail>
void add_params(request_params& params, std::string_view key, T const& value, TTail const&... tail)
{
    params.add(key, value);
    add_params(params, tail...);
}

template <class... TArgs>
request_params make_params(TArgs const&... args)
{
    request_params result;
    add_params(result, args...);
    return result;
}

inline std::expected<std::string, error> encode_request(std::string_view method, request_params const& params, std::int64_t id)
{
    std::string_view fields;
    if (params.view().get(fields))
    {
        return std::unexpected(error{error_kind::kProtocol, 0, "Could not encode request"});
    }
    builder json;
    json.start_object();
    json.append_key_value("jsonrpc", std::string_view("2.0"));
    json.append_comma();
    json.append_key_value("method", method);
    json.append_comma();
    json.escape_and_append_with_quotes("params");
    json.append_colon();
    json.start_object();
    json.append_raw(fields);
    json.end_object();
    json.append_comma();
    json.append_key_value("id", id);
    json.end_object();
    std::string_view payload;
    if (json.view().get(payload))
    {
        return std::unexpected(error{error_kind::kProtocol, 0, "Could not encode request"});
    }
    if (payload.size() > kMaxWebsocketRequestSize)
    {
        return std::unexpected(error{error_kind::kProtocol, 0, "Request exceeds 64 KiB"});
    }
    return std::string(payload);
}

template <class TObject>
std::optional<dom::element> find_field(TObject object, std::string_view key)
{
    dom::element value;
    return object.at_key(key).get(value) ? std::nullopt : std::optional(value);
}

template <class T>
bool read_payload(dom::element value, T& result);

template <class T>
bool read_member(std::optional<dom::element> value, T& result)
{
    return !value || value->is_null() || read_payload(*value, result);
}

template <class T>
bool read_member(std::optional<dom::element> value, std::optional<T>& result)
{
    if (!value || value->is_null())
    {
        result.reset();
        return true;
    }
    return read_payload(*value, result.emplace());
}

inline bool read_flat_avatar(dom::object object, avatar_state& value)
{
    return read_member(find_field(object, "avatar_revision"), value.revision) && read_member(find_field(object, "has_avatar"), value.present);
}

template <class T>
bool read_fields(dom::object object, T& result)
{
    bool ok = true;
    boost::pfr::for_each_field(result,
                               [&](auto& member, auto index)
                               {
                                   auto field = find_field(object, boost::pfr::get_name<decltype(index)::value, T>());
                                   if constexpr (std::is_same_v<std::remove_cvref_t<decltype(member)>, avatar_state>)
                                   {
                                       if (!field && !read_flat_avatar(object, member))
                                       {
                                           ok = false;
                                       }
                                   }
                                   ok = ok && read_member(field, member);
                               });
    return ok;
}

template <class T>
bool read_payload(dom::element value, T& result)
{
    if constexpr (std::is_enum_v<T>)
    {
        if (std::string_view name; !value.get(name))
        {
            return read_enumerator(name, result);
        }
        std::int64_t number = 0;
        if (value.get(number))
        {
            return false;
        }
        result = static_cast<T>(number);
        return true;
    }
    else if constexpr (std::is_same_v<T, std::string>)
    {
        std::string_view string;
        if (value.get(string))
        {
            return false;
        }
        result.assign(string);
        return true;
    }
    else if constexpr (std::is_arithmetic_v<T>)
    {
        return !value.get(result);
    }
    else if constexpr (std::ranges::range<T>)
    {
        dom::array array;
        if (value.get(array))
        {
            return false;
        }
        result.reserve(array.size());
        for (auto entry : array)
        {
            if (!read_payload(entry, result.emplace_back()))
            {
                return false;
            }
        }
        return true;
    }
    else
    {
        dom::object object;
        return !value.get(object) && read_fields(object, result);
    }
}

template <class T>
std::optional<T> read_payload(dom::element value)
{
    T result{};
    return read_payload(value, result) ? std::optional(std::move(result)) : std::nullopt;
}

inline error make_error(error_kind kind, std::string message, int code = 0)
{
    error value;
    value.kind = kind;
    value.code = code;
    value.message = std::move(message);
    return value;
}

std::optional<std::int64_t> integer_field(auto object, std::string_view key)
{
    auto value = find_field(object, key);
    return value ? read_payload<std::int64_t>(*value) : std::nullopt;
}

}
#endif
