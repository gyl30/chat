#ifndef CHAT_SRC_JSON_CODEC_HPP
#define CHAT_SRC_JSON_CODEC_HPP

#include <array>
#include <cstddef>
#include <limits>
#include <optional>
#include <ranges>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>

#include <boost/pfr.hpp>
#include <simdjson.h>

namespace json_codec
{

template <class T>
struct is_optional : std::false_type
{
};

template <class T>
struct is_optional<std::optional<T>> : std::true_type
{
};

template <class T>
concept defaulted_fields = requires { T::kDefaultedFields; };

template <class T>
bool is_defaulted(std::string_view name)
{
    if constexpr (defaulted_fields<T>)
    {
        for (auto const field : T::kDefaultedFields)
        {
            if (field == name)
            {
                return true;
            }
        }
    }
    return false;
}

template <class T, class TValue>
simdjson::error_code read(TValue&& value, T& result);

template <class T, class TObject>
simdjson::error_code read_object(TObject& object, T& result)
{
    constexpr std::size_t kCount = boost::pfr::tuple_size_v<T>;
    std::array<bool, kCount> seen{};
    for (auto entry : object)
    {
        std::string_view key;
        if (auto error = entry.unescaped_key().get(key))
        {
            return error;
        }
        simdjson::ondemand::value field;
        if (auto error = entry.value().get(field))
        {
            return error;
        }
        simdjson::error_code failure = simdjson::UNEXPECTED_ERROR;
        [&]<std::size_t... TIndex>(std::index_sequence<TIndex...>)
        {
            auto const match = [&]<std::size_t TField>(std::integral_constant<std::size_t, TField>)
            {
                if (key == boost::pfr::get_name<TField, T>())
                {
                    seen[TField] = true;
                    failure = read(field, boost::pfr::get<TField>(result));
                }
            };
            (match(std::integral_constant<std::size_t, TIndex>{}), ...);
        }(std::make_index_sequence<kCount>{});
        if (failure)
        {
            return failure;
        }
    }
    simdjson::error_code missing = simdjson::SUCCESS;
    [&]<std::size_t... TIndex>(std::index_sequence<TIndex...>)
    {
        auto const check = [&]<std::size_t TField>(std::integral_constant<std::size_t, TField>)
        {
            using member = std::remove_cvref_t<decltype(boost::pfr::get<TField>(result))>;
            if (!seen[TField] && !is_optional<member>::value && !is_defaulted<T>(boost::pfr::get_name<TField, T>()))
            {
                missing = simdjson::NO_SUCH_FIELD;
            }
        };
        (check(std::integral_constant<std::size_t, TIndex>{}), ...);
    }(std::make_index_sequence<kCount>{});
    return missing;
}

template <class T, class TValue>
simdjson::error_code read(TValue&& value, T& result)
{
    if constexpr (is_optional<T>::value)
    {
        bool null = false;
        if (auto error = value.is_null().get(null))
        {
            return error;
        }
        if (null)
        {
            result.reset();
            return simdjson::SUCCESS;
        }
        return read(value, result.emplace());
    }
    else if constexpr (std::is_same_v<T, bool>)
    {
        return value.get_bool().get(result);
    }
    else if constexpr (std::is_integral_v<T> && std::is_signed_v<T>)
    {
        std::int64_t number = 0;
        if (auto error = value.get_int64().get(number))
        {
            return error;
        }
        if (number < std::numeric_limits<T>::min() || number > std::numeric_limits<T>::max())
        {
            return simdjson::NUMBER_OUT_OF_RANGE;
        }
        result = static_cast<T>(number);
        return simdjson::SUCCESS;
    }
    else if constexpr (std::is_integral_v<T>)
    {
        std::uint64_t number = 0;
        if (auto error = value.get_uint64().get(number))
        {
            return error;
        }
        if (number > std::numeric_limits<T>::max())
        {
            return simdjson::NUMBER_OUT_OF_RANGE;
        }
        result = static_cast<T>(number);
        return simdjson::SUCCESS;
    }
    else if constexpr (std::is_floating_point_v<T>)
    {
        return value.get_double().get(result);
    }
    else if constexpr (std::is_same_v<T, std::string>)
    {
        std::string_view text;
        if (auto error = value.get_string().get(text))
        {
            return error;
        }
        result.assign(text);
        return simdjson::SUCCESS;
    }
    else if constexpr (std::ranges::range<T>)
    {
        simdjson::ondemand::array array;
        if (auto error = value.get_array().get(array))
        {
            return error;
        }
        result.clear();
        for (auto entry : array)
        {
            simdjson::ondemand::value item;
            if (auto error = entry.get(item))
            {
                return error;
            }
            if (auto error = read(item, result.emplace_back()))
            {
                return error;
            }
        }
        return simdjson::SUCCESS;
    }
    else
    {
        static_assert(std::is_aggregate_v<T>, "JSON structs must be aggregates");
        simdjson::ondemand::object object;
        if (auto error = value.get_object().get(object))
        {
            return error;
        }
        return read_object(object, result);
    }
}

template <class T>
void write(simdjson::builder::string_builder& out, T const& value)
{
    if constexpr (is_optional<T>::value)
    {
        value ? write(out, *value) : out.append_null();
    }
    else if constexpr (std::is_convertible_v<T const&, std::string_view>)
    {
        out.escape_and_append_with_quotes(std::string_view(value));
    }
    else if constexpr (std::is_arithmetic_v<T>)
    {
        out.append(value);
    }
    else if constexpr (std::ranges::range<T>)
    {
        out.start_array();
        bool first = true;
        for (auto const& entry : value)
        {
            if (!first)
            {
                out.append_comma();
            }
            first = false;
            write(out, entry);
        }
        out.end_array();
    }
    else
    {
        static_assert(std::is_aggregate_v<T>, "JSON structs must be aggregates");
        out.start_object();
        boost::pfr::for_each_field(value,
                                   [&](auto const& member, auto index)
                                   {
                                       if (index != 0)
                                       {
                                           out.append_comma();
                                       }
                                       out.escape_and_append_with_quotes(boost::pfr::get_name<decltype(index)::value, T>());
                                       out.append_colon();
                                       write(out, member);
                                   });
        out.end_object();
    }
}

template <class T>
simdjson::simdjson_result<std::string> to_string(T const& value)
{
    simdjson::builder::string_builder out;
    write(out, value);
    std::string_view view;
    if (auto error = out.view().get(view))
    {
        return error;
    }
    return std::string(view);
}

}

#endif
