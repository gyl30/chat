#ifndef CHAT_SRC_JSON_RPC_HPP
#define CHAT_SRC_JSON_RPC_HPP

#include <string>
#include <string_view>
#include <type_traits>
#include <utility>

#include <simdjson.h>
#include <chat/rpc_error.hpp>

#include "json_codec.hpp"

struct json_rpc_id
{
    bool present = false;
    std::string json;
};

struct json_rpc_params
{
    bool present = false;
    std::string json;

    bool read(auto& value)
    {
        simdjson::ondemand::parser parser;
        simdjson::ondemand::document document;
        return present && !parser.iterate(json).get(document) && !json_codec::read(document, value) && document.at_end();
    }
};

struct json_rpc_request
{
    std::string method;
    json_rpc_params params;
    json_rpc_id id;
};

simdjson::error_code parse_json_rpc_request(std::string& input, json_rpc_request& request, std::string& response);

simdjson::error_code serialize_json_rpc_success(std::string_view result_json, json_rpc_id id, std::string& response);

simdjson::error_code serialize_json_rpc_error(chat::rpc_error code, std::string_view message, json_rpc_id id, std::string& response);

simdjson::error_code serialize_json_rpc_server_error(json_rpc_id id, std::string& response);

simdjson::error_code serialize_json_rpc_method_not_found(json_rpc_id id, std::string& response);

simdjson::error_code serialize_json_rpc_invalid_params(json_rpc_id id, std::string& response);

struct json_rpc_no_params
{
};

struct json_rpc_raw
{
    std::string_view json;
};

template <class T>
simdjson::simdjson_result<std::string> json_rpc_notification(std::string_view method, T const& params)
{
    simdjson::builder::string_builder out;
    out.append_raw(R"({"jsonrpc":"2.0","method":)");
    out.escape_and_append_with_quotes(method);
    out.append_raw(R"(,"params":)");
    json_codec::write(out, params);
    out.end_object();
    std::string_view view;
    if (auto error = out.view().get(view))
    {
        return error;
    }
    return std::string(view);
}

template <class T>
simdjson::error_code serialize_json_rpc_field(std::string_view key, T const& value, json_rpc_id id, std::string& response)
{
    simdjson::builder::string_builder out;
    out.start_object();
    out.escape_and_append_with_quotes(key);
    out.append_colon();
    if constexpr (std::is_same_v<T, json_rpc_raw>)
    {
        out.append_raw(value.json);
    }
    else
    {
        json_codec::write(out, value);
    }
    out.end_object();
    std::string_view view;
    if (auto error = out.view().get(view))
    {
        return error;
    }
    return serialize_json_rpc_success(view, std::move(id), response);
}

template <class T>
simdjson::error_code serialize_json_rpc_value(T const& value, json_rpc_id id, std::string& response)
{
    std::string json;
    if (auto error = json_codec::to_string(value).get(json))
    {
        return error;
    }
    return serialize_json_rpc_success(json, std::move(id), response);
}

#endif
