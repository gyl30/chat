#include <string>
#include <utility>
#include <string_view>

#include <simdjson.h>

#include "json_codec.hpp"
#include "json_rpc.hpp"

struct json_rpc_request_message
{
    std::string jsonrpc;
    std::string method;
    json_rpc_params params;
    json_rpc_id id;
};

namespace
{

std::string_view trim_json_whitespace(std::string_view value)
{
    while (!value.empty() && (value.back() == ' ' || value.back() == '\t' || value.back() == '\r' || value.back() == '\n'))
    {
        value.remove_suffix(1);
    }
    return value;
}

bool is_json_syntax_error(simdjson::error_code error)
{
    switch (error)
    {
        case simdjson::TAPE_ERROR:
        case simdjson::STRING_ERROR:
        case simdjson::T_ATOM_ERROR:
        case simdjson::F_ATOM_ERROR:
        case simdjson::N_ATOM_ERROR:
        case simdjson::NUMBER_ERROR:
        case simdjson::UTF8_ERROR:
        case simdjson::EMPTY:
        case simdjson::UNESCAPED_CHARS:
        case simdjson::UNCLOSED_STRING:
        case simdjson::INCOMPLETE_ARRAY_OR_OBJECT:
        case simdjson::TRAILING_CONTENT:
            return true;
        default:
            return false;
    }
}

}

simdjson::error_code read_id(simdjson::ondemand::value& value, json_rpc_id& id)
{
    simdjson::ondemand::json_type type;
    auto error = value.type().get(type);
    if (error)
    {
        return error;
    }

    if (type != simdjson::ondemand::json_type::string && type != simdjson::ondemand::json_type::number && type != simdjson::ondemand::json_type::null)
    {
        return simdjson::INCORRECT_TYPE;
    }

    auto raw = trim_json_whitespace(value.raw_json_token());
    if (type == simdjson::ondemand::json_type::string)
    {
        std::string_view decoded;
        error = value.get_string().get(decoded);
        (void)decoded;
    }
    else if (type == simdjson::ondemand::json_type::number)
    {
        double number = 0;
        error = value.get_double().get(number);
        (void)number;
    }
    else
    {
        bool is_null = false;
        error = value.is_null().get(is_null);
        if (!error && !is_null)
        {
            error = simdjson::INCORRECT_TYPE;
        }
    }

    if (error)
    {
        return error;
    }

    id.present = true;
    id.json.assign(raw);
    return simdjson::SUCCESS;
}

simdjson::error_code read_params(simdjson::ondemand::value& value, json_rpc_params& params)
{
    simdjson::ondemand::json_type type;
    auto error = value.type().get(type);
    if (error)
    {
        return error;
    }
    if (type != simdjson::ondemand::json_type::object && type != simdjson::ondemand::json_type::array)
    {
        return simdjson::INCORRECT_TYPE;
    }

    std::string_view raw;
    error = value.raw_json().get(raw);
    if (error)
    {
        return error;
    }

    params.present = true;
    params.json.assign(raw);
    return simdjson::SUCCESS;
}

simdjson::error_code read_message(simdjson::ondemand::document& document, json_rpc_request_message& message)
{
    simdjson::ondemand::object object;
    if (auto error = document.get_object().get(object))
    {
        return error;
    }
    bool has_version = false;
    bool has_method = false;
    simdjson::error_code field_error = simdjson::SUCCESS;
    for (auto entry : object)
    {
        std::string_view key;
        simdjson::ondemand::value value;
        if (auto error = entry.unescaped_key().get(key))
        {
            return error;
        }
        if (auto error = entry.value().get(value))
        {
            return error;
        }
        simdjson::error_code error = simdjson::SUCCESS;
        if (key == "jsonrpc")
        {
            error = json_codec::read(value, message.jsonrpc);
            has_version = !error;
        }
        else if (key == "method")
        {
            error = json_codec::read(value, message.method);
            has_method = !error;
        }
        else if (key == "params")
        {
            error = read_params(value, message.params);
        }
        else if (key == "id")
        {
            error = read_id(value, message.id);
        }
        if (is_json_syntax_error(error))
        {
            return error;
        }
        if (error && !field_error)
        {
            field_error = error;
        }
    }
    if (field_error)
    {
        return field_error;
    }
    return has_version && has_method ? simdjson::SUCCESS : simdjson::NO_SUCH_FIELD;
}

simdjson::error_code write_response(simdjson::builder::string_builder& out, std::string& response)
{
    out.end_object();
    std::string_view view;
    if (auto error = out.view().get(view))
    {
        return error;
    }
    response.assign(view);
    return simdjson::SUCCESS;
}

namespace
{

constexpr std::string_view kJsonRpcVersion = "2.0";

using enum chat::rpc_error;

constexpr std::string_view kParseErrorMessage = "Parse error";
constexpr std::string_view kInvalidRequestMessage = "Invalid Request";
constexpr std::string_view kMethodNotFoundMessage = "Method not found";
constexpr std::string_view kInvalidParamsMessage = "Invalid params";
constexpr std::string_view kServerErrorMessage = "Server error";

json_rpc_id null_id()
{
    json_rpc_id id;
    id.present = true;
    id.json = "null";
    return id;
}

simdjson::error_code serialize_error(chat::rpc_error code, std::string_view message, json_rpc_id id, std::string& response)
{
    simdjson::builder::string_builder out;
    out.start_object();
    out.append_key_value("jsonrpc", kJsonRpcVersion);
    out.append_comma();
    out.escape_and_append_with_quotes("error");
    out.append_colon();
    out.start_object();
    out.append_key_value("code", std::to_underlying(code));
    out.append_comma();
    out.append_key_value("message", message);
    out.end_object();
    out.append_comma();
    out.escape_and_append_with_quotes("id");
    out.append_colon();
    out.append_raw(id.json);
    return write_response(out, response);
}

}

simdjson::error_code parse_json_rpc_request(std::string& input, json_rpc_request& request, std::string& response)
{
    request = {};
    response.clear();

    simdjson::ondemand::parser parser;
    simdjson::ondemand::document document;
    auto error = parser.iterate(input).get(document);
    if (error)
    {
        if (is_json_syntax_error(error))
        {
            return serialize_error(kParseError, kParseErrorMessage, null_id(), response);
        }
        return error;
    }

    json_rpc_request_message message{};
    error = read_message(document, message);
    if (error)
    {
        if (is_json_syntax_error(error))
        {
            return serialize_error(kParseError, kParseErrorMessage, null_id(), response);
        }
        if (error == simdjson::INCORRECT_TYPE || error == simdjson::NO_SUCH_FIELD || error == simdjson::BIGINT_ERROR ||
            error == simdjson::NUMBER_OUT_OF_RANGE)
        {
            return serialize_error(kInvalidRequest, kInvalidRequestMessage, message.id.present ? std::move(message.id) : null_id(), response);
        }
        return error;
    }

    if (!document.at_end())
    {
        document.rewind();
        std::string_view raw;
        error = document.raw_json().get(raw);
        if (error)
        {
            if (is_json_syntax_error(error))
            {
                return serialize_error(kParseError, kParseErrorMessage, null_id(), response);
            }
            return error;
        }
        if (!document.at_end())
        {
            return serialize_error(kParseError, kParseErrorMessage, null_id(), response);
        }
    }

    if (message.jsonrpc != kJsonRpcVersion)
    {
        return serialize_error(kInvalidRequest, kInvalidRequestMessage, message.id.present ? std::move(message.id) : null_id(), response);
    }

    request.method = std::move(message.method);
    request.params = std::move(message.params);
    request.id = std::move(message.id);
    return simdjson::SUCCESS;
}

simdjson::error_code serialize_json_rpc_success(std::string_view result_json, json_rpc_id id, std::string& response)
{
    simdjson::builder::string_builder out;
    out.start_object();
    out.append_key_value("jsonrpc", kJsonRpcVersion);
    out.append_comma();
    out.escape_and_append_with_quotes("result");
    out.append_colon();
    out.append_raw(result_json);
    out.append_comma();
    out.escape_and_append_with_quotes("id");
    out.append_colon();
    out.append_raw(id.json);
    return write_response(out, response);
}

simdjson::error_code serialize_json_rpc_error(chat::rpc_error code, std::string_view message, json_rpc_id id, std::string& response)
{
    return serialize_error(code, message, std::move(id), response);
}

simdjson::error_code serialize_json_rpc_method_not_found(json_rpc_id id, std::string& response)
{
    return serialize_json_rpc_error(kMethodNotFound, kMethodNotFoundMessage, std::move(id), response);
}

simdjson::error_code serialize_json_rpc_server_error(json_rpc_id id, std::string& response)
{
    return serialize_json_rpc_error(kServerError, kServerErrorMessage, std::move(id), response);
}

simdjson::error_code serialize_json_rpc_invalid_params(json_rpc_id id, std::string& response)
{
    return serialize_json_rpc_error(kInvalidParams, kInvalidParamsMessage, std::move(id), response);
}
