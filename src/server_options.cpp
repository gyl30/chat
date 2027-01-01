#include "server_options.hpp"

#include <array>
#include <charconv>
#include <cstdlib>
#include <format>
#include <string_view>
#include <system_error>

namespace
{
constexpr std::string_view kPresignAlphabet = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._:[]";

std::string environment(char const* name)
{
    auto const* value = std::getenv(name);
    return value != nullptr ? value : "";
}

template <class T>
bool parse_positive(std::string_view input, T& value)
{
    auto const [ptr, ec] = std::from_chars(input.data(), input.data() + input.size(), value);
    return ec == std::errc{} && ptr == input.data() + input.size() && value != 0;
}

std::expected<void, std::string> read_arguments(int argc, char const* const* argv, server_options& options)
{
    std::array<std::string_view, 3> positional{};
    std::size_t count = 0;
    bool flags = true;
    std::optional<std::string> bind;
    for (int i = 1; i < argc; ++i)
    {
        std::string_view const arg = argv[i];
        if (flags && arg == "--")
        {
            flags = false;
            continue;
        }
        if (!flags || !arg.starts_with('-'))
        {
            if (count == positional.size())
            {
                return std::unexpected(std::format("unexpected argument: {}", arg));
            }
            positional[count++] = arg;
            continue;
        }
        auto const equals = arg.find('=');
        auto const name = arg.substr(0, equals);
        if (name != "--bind" && name != "--tls-cert" && name != "--tls-key")
        {
            return std::unexpected(std::format("unknown option: {}", name));
        }
        auto& destination = name == "--bind" ? bind : name == "--tls-cert" ? options.certificate_file : options.private_key_file;
        if (destination || (equals == arg.npos && (i + 1 == argc || std::string_view(argv[i + 1]).starts_with("--"))))
        {
            return std::unexpected(std::format("{} requires exactly one value", name));
        }
        destination = equals == arg.npos ? std::string_view(argv[++i]) : arg.substr(equals + 1);
    }
    if (count != positional.size())
    {
        return std::unexpected(std::format("usage: {} <port> <max-connections> <sqlite-file> [--bind IP] [--tls-cert FILE --tls-key FILE]", argv[0]));
    }
    if (!parse_positive(positional[0], options.port))
    {
        return std::unexpected(std::format("invalid port: {}", positional[0]));
    }
    if (!parse_positive(positional[1], options.max_connections))
    {
        return std::unexpected(std::format("invalid max-connections: {}", positional[1]));
    }
    options.database_path = positional[2];
    if (bind)
    {
        auto [ec, address] = boost::corosio::make_ip_address(*bind);
        if (ec)
        {
            return std::unexpected(std::format("invalid bind address: {}", *bind));
        }
        options.bind = address;
    }
    if (options.certificate_file.has_value() != options.private_key_file.has_value())
    {
        return std::unexpected("--tls-cert and --tls-key must be specified together");
    }
    return {};
}

std::expected<s3_settings, std::string> read_storage_settings()
{
    s3_settings settings{
        .endpoint = environment("CHAT_S3_ENDPOINT"),
        .bucket = environment("CHAT_S3_BUCKET"),
        .access_key = environment("CHAT_S3_ACCESS_KEY"),
        .secret_key = environment("CHAT_S3_SECRET_KEY"),
        .region = environment("CHAT_S3_REGION"),
        .presign_endpoint = environment("CHAT_S3_PRESIGN_ENDPOINT"),
    };
    auto const https = environment("CHAT_S3_HTTPS");
    if (settings.endpoint.empty() || settings.bucket.empty() || settings.access_key.empty() || settings.secret_key.empty() ||
        (!https.empty() && https != "0" && https != "1"))
    {
        return std::unexpected(
            "set CHAT_S3_ENDPOINT, CHAT_S3_BUCKET, CHAT_S3_ACCESS_KEY, and CHAT_S3_SECRET_KEY. "
            "CHAT_S3_HTTPS is optional and accepts 0 or 1");
    }
    if (settings.presign_endpoint.find_first_not_of(kPresignAlphabet) != std::string::npos)
    {
        return std::unexpected("CHAT_S3_PRESIGN_ENDPOINT must be a host with an optional port, without a scheme or path");
    }
    settings.https = https != "0";
    if (settings.region.empty())
    {
        settings.region = "us-east-1";
    }
    return settings;
}
}

std::expected<server_options, std::string> read_server_options(int argc, char const* const* argv)
{
    server_options options;
    if (auto result = read_arguments(argc, argv, options); !result)
    {
        return std::unexpected(std::move(result.error()));
    }
    if (auto const* directory = std::getenv("CHAT_UPDATE_DIR"))
    {
        auto const& root = options.update_directory.emplace(directory);
        std::error_code error;
        if (!root.is_absolute() || !std::filesystem::is_directory(std::filesystem::symlink_status(root, error)))
        {
            return std::unexpected("CHAT_UPDATE_DIR must be an absolute directory, not a symlink");
        }
    }
    auto storage = read_storage_settings();
    if (!storage)
    {
        return std::unexpected(std::move(storage.error()));
    }
    options.storage = std::move(*storage);
    return options;
}
