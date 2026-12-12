#include "server_options.hpp"

#include <charconv>
#include <cstdlib>
#include <string_view>
#include <system_error>

#include <format>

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

std::expected<void, std::string> read_tls_options(int argc, char const* const* argv, server_options& options)
{
    for (int i = 4; i < argc; ++i)
    {
        std::string_view const option = argv[i];
        if (i + 1 >= argc || (option != "--tls-cert" && option != "--tls-key"))
        {
            return std::unexpected("TLS options must be --tls-cert fullchain.pem and --tls-key key.pem");
        }
        auto& destination = option == "--tls-cert" ? options.certificate_file : options.private_key_file;
        if (destination)
        {
            return std::unexpected("TLS options may only be specified once");
        }
        destination = argv[++i];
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
    if (argc < 4)
    {
        return std::unexpected(std::format("usage: {} <port> <max-connections> <sqlite-file> [--tls-cert fullchain.pem --tls-key key.pem]", argv[0]));
    }
    server_options options;
    if (!parse_positive(argv[1], options.port))
    {
        return std::unexpected(std::format("invalid port: {}", argv[1]));
    }
    if (!parse_positive(argv[2], options.max_connections))
    {
        return std::unexpected(std::format("invalid max-connections: {}", argv[2]));
    }
    options.database_path = argv[3];
    if (auto tls = read_tls_options(argc, argv, options); !tls)
    {
        return std::unexpected(std::move(tls.error()));
    }
    auto storage = read_storage_settings();
    if (!storage)
    {
        return std::unexpected(std::move(storage.error()));
    }
    options.storage = std::move(*storage);
    return options;
}
