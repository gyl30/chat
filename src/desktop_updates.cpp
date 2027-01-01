#include "desktop_updates.hpp"

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <expected>
#include <memory>
#include <optional>
#include <string_view>
#include <system_error>

#include <fcntl.h>
#ifdef _WIN32
#include <io.h>
#include <windows.h>
#else
#include <sys/stat.h>
#include <unistd.h>
#endif

#include <boost/capy/buffers.hpp>
#include <boost/corosio/timeout.hpp>
#include <boost/http/field.hpp>
#include <boost/http/method.hpp>
#include <boost/http/status.hpp>
#include <boost/scope/scope_exit.hpp>
#include <boost/scope/unique_fd.hpp>

#include "blocking_worker.hpp"

namespace
{
namespace http = boost::http;

constexpr auto kPrefix = std::string_view("/api/v1/updates/");
constexpr std::size_t kBlock = 64 * 1024;

struct artifact
{
    std::string_view type;
    std::size_t limit;
};

std::optional<artifact> describe(std::string_view name)
{
    if (name.ends_with(".bin") && name.size() == 68 && name.substr(0, 64).find_first_not_of("0123456789abcdef") == name.npos)
    {
        return artifact{"application/octet-stream", 128 * 1024 * 1024};
    }
    if (name.starts_with("qt-") || name.starts_with("iced-"))
    {
        auto const target = name.substr(name.find('-') + 1);
        if (target == "linux-x86_64.json" || target == "linux-aarch64.json" || target == "windows-x86_64.json")
        {
            return artifact{"application/json", 64 * 1024};
        }
    }
    return std::nullopt;
}

struct download
{
    boost::scope::unique_fd fd;
    std::size_t size = 0;

    std::expected<void, std::errc> open(std::filesystem::path const& path, std::size_t limit)
    {
#ifdef _WIN32
        auto handle = CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING,
                                  FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
        if (handle == INVALID_HANDLE_VALUE)
        {
            return std::unexpected(std::errc::no_such_file_or_directory);
        }
        fd.reset(_open_osfhandle(reinterpret_cast<std::intptr_t>(handle), _O_RDONLY | _O_BINARY | _O_NOINHERIT));
        if (!fd.allocated())
        {
            CloseHandle(handle);
            return std::unexpected(std::errc::io_error);
        }
        BY_HANDLE_FILE_INFORMATION info{};
        if (GetFileType(handle) != FILE_TYPE_DISK || !GetFileInformationByHandle(handle, &info) ||
            (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) ||
            info.nFileSizeHigh != 0 || info.nFileSizeLow > limit)
        {
            return std::unexpected(std::errc::invalid_argument);
        }
        size = info.nFileSizeLow;
#else
        fd.reset(::open(path.c_str(), O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK));
        struct stat info{};
        if (!fd.allocated() || fstat(fd.get(), &info) != 0 || !S_ISREG(info.st_mode) || info.st_size < 0 ||
            static_cast<std::uint64_t>(info.st_size) > limit)
        {
            return std::unexpected(std::errc::invalid_argument);
        }
        size = static_cast<std::size_t>(info.st_size);
#endif
        return {};
    }

    std::expected<std::size_t, std::errc> read(char* buffer, std::size_t count) const
    {
#ifdef _WIN32
        auto const n = _read(fd.get(), buffer, static_cast<unsigned>(count));
#else
        auto const n = ::read(fd.get(), buffer, count);
#endif
        if (n <= 0)
        {
            return std::unexpected(std::errc::io_error);
        }
        return static_cast<std::size_t>(n);
    }
};

struct feed
{
    std::filesystem::path root;
    std::size_t available;
    blocking_worker files{4};
};

std::errc busy(blocking_worker::unavailable) { return std::errc::resource_unavailable_try_again; }

http::route_task finish(http::route_params& params)
{
    auto [ec] = co_await params.res_body.write_eof();
    if (ec)
    {
        co_return http::route_error(ec);
    }
    co_return http::route_done;
}

http::route_task serve(feed& updates, http::route_params& params)
{
    std::string_view const path = params.url.encoded_path();
    if (!path.starts_with(kPrefix))
    {
        co_return http::route_next;
    }
    auto const name = path.substr(kPrefix.size());
    if (name.empty() || name.contains('/'))
    {
        co_return http::route_next;
    }
    if (params.req.method() != http::method::get && params.req.method() != http::method::head)
    {
        params.res.set(http::field::allow, "GET, HEAD");
        params.status(http::status::method_not_allowed).res.set_payload_size(0);
        co_return co_await finish(params);
    }
    auto const entry = describe(name);
    if (!entry)
    {
        params.status(http::status::not_found).res.set_payload_size(0);
        co_return co_await finish(params);
    }
    if (updates.available == 0)
    {
        params.res.set(http::field::retry_after, "1");
        params.status(http::status::service_unavailable).res.set_payload_size(0);
        co_return co_await finish(params);
    }
    --updates.available;
    boost::scope::scope_exit release([&] { ++updates.available; });
    download file;
    auto opened = co_await updates.files.run([&] { return file.open(updates.root / name, entry->limit); }, busy);
    if (!opened)
    {
        params.status(http::status::not_found).res.set_payload_size(0);
        co_return co_await finish(params);
    }

    params.res.set(http::field::content_type, entry->type);
    params.res.set(http::field::cache_control, "no-store");
    params.res.set_payload_size(file.size);
    if (params.req.method() == http::method::get && file.size != 0)
    {
        auto buffer = std::make_unique_for_overwrite<char[]>(kBlock);
        auto const deadline = std::chrono::steady_clock::now() + std::chrono::minutes(30);
        for (auto remaining = file.size; remaining > 0;)
        {
            auto count = co_await updates.files.run([&] { return file.read(buffer.get(), std::min(kBlock, remaining)); }, busy);
            if (!count)
            {
                co_return http::route_error(std::make_error_code(count.error()));
            }
            auto [ec, written] = co_await boost::corosio::timeout(params.res_body.write(boost::capy::const_buffer(buffer.get(), *count)), deadline);
            if (ec || written != *count)
            {
                co_return http::route_error(ec ? ec : std::make_error_code(std::errc::io_error));
            }
            remaining -= written;
        }
    }
    co_return co_await finish(params);
}
}

void add_desktop_updates(http::router<http::route_params>& router, std::filesystem::path const& root, std::size_t connections)
{
    auto updates = std::make_shared<feed>(root, std::clamp<std::size_t>(connections / 4, 1, 4));
    router.use([updates](http::route_params& params) { return serve(*updates, params); });
}
