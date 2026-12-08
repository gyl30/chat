#include "rpc_decode.hpp"
#include "rpc_payload.hpp"

namespace chat::detail
{

bool parse_avatar_state(dom::object object, avatar_state& value) { return read_flat_avatar(object, value); }

std::string string_field(dom::object object, std::string_view key)
{
    std::string value;
    read_member(find_field(object, key), value);
    return value;
}

bool parse_user(dom::object object, user& value) { return read_fields(object, value); }

std::optional<friendship_state> parse_friendship_state(std::optional<dom::element> value)
{
    return value ? read_payload<friendship_state>(*value) : std::nullopt;
}

bool parse_reaction_update(dom::object object, reaction_update& value) { return read_fields(object, value); }

bool parse_message(dom::object object, message& value) { return read_fields(object, value); }

std::expected<messages_result, error> parse_message_page(dom::element response)
{
    messages_result result;
    if (!read_payload(response, result))
    {
        return std::unexpected(make_error(error_kind::protocol, "Invalid get_messages result"));
    }
    return result;
}

bool parse_receipt(dom::object fields, message& value)
{
    bool hidden = false;
    if (!read_member(find_field(fields, "hidden"), hidden) || !read_fields(fields, value))
    {
        return false;
    }
    value.acknowledgement_only = hidden;
    return true;
}

bool parse_presence(dom::object object, presence& value) { return read_fields(object, value); }

std::expected<conversation, error> parse_conversation(dom::element const& value)
{
    conversation item;
    if (!read_payload(value, item))
    {
        return std::unexpected(make_error(error_kind::protocol, "Invalid conversation"));
    }
    return item;
}

}
