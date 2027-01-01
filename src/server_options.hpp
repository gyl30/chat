#ifndef CHAT_SRC_SERVER_OPTIONS_HPP
#define CHAT_SRC_SERVER_OPTIONS_HPP

#include <cstddef>
#include <cstdint>
#include <expected>
#include <filesystem>
#include <optional>
#include <string>

#include <boost/corosio/ip_address.hpp>

#include "s3_objects.hpp"

struct server_options
{
    boost::corosio::ip_address bind;
    std::optional<std::filesystem::path> update_directory;
    std::uint16_t port = 0;
    std::size_t max_connections = 0;
    std::string database_path;
    std::optional<std::string> certificate_file;
    std::optional<std::string> private_key_file;
    s3_settings storage;
};

std::expected<server_options, std::string> read_server_options(int argc, char const* const* argv);

#endif
