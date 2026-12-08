#ifndef CHAT_CLIENT_INCLUDE_CHAT_SERVER_URL_HPP
#define CHAT_CLIENT_INCLUDE_CHAT_SERVER_URL_HPP

#include <optional>
#include <string>
#include <string_view>

namespace chat
{

struct server_url
{
    std::string host;
    std::string port;
    std::string host_header;
    std::string target;
    bool tls = false;
};

std::optional<server_url> parse_server_url(std::string_view url);

}

#endif
