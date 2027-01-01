#include "exclusive_file_lock.hpp"

#include <utility>

#if defined(_WIN32)
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <filesystem>
#include <sys/file.h>
#include <unistd.h>
#endif

namespace
{
constexpr std::intptr_t kClosed = -1;
}

exclusive_file_lock::exclusive_file_lock(exclusive_file_lock&& other) noexcept : handle_(std::exchange(other.handle_, kClosed)) {}

#if defined(_WIN32)

namespace
{
std::expected<std::wstring, std::error_code> widen(std::string const& utf8)
{
    auto const size = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8.data(), static_cast<int>(utf8.size()), nullptr, 0);
    if (size <= 0)
    {
        return std::unexpected(std::error_code(static_cast<int>(GetLastError()), std::system_category()));
    }
    std::wstring wide(static_cast<std::size_t>(size), L'\0');
    MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, utf8.data(), static_cast<int>(utf8.size()), wide.data(), size);
    return wide;
}
}

std::expected<exclusive_file_lock, std::error_code> exclusive_file_lock::acquire(std::string const& path)
{
    auto const wide = widen(path);
    if (!wide)
    {
        return std::unexpected(wide.error());
    }
    auto const handle = CreateFileW(
        wide->c_str(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (handle == INVALID_HANDLE_VALUE)
    {
        return std::unexpected(std::error_code(static_cast<int>(GetLastError()), std::system_category()));
    }
    OVERLAPPED region{};
    region.OffsetHigh = 0x100;
    if (!LockFileEx(handle, LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY, 0, 1, 0, &region))
    {
        auto const code = static_cast<int>(GetLastError());
        CloseHandle(handle);
        return std::unexpected(std::error_code(code, std::system_category()));
    }
    return exclusive_file_lock(reinterpret_cast<std::intptr_t>(handle));
}

exclusive_file_lock::~exclusive_file_lock()
{
    if (handle_ != kClosed)
    {
        CloseHandle(reinterpret_cast<HANDLE>(handle_));
    }
}

#else

std::expected<exclusive_file_lock, std::error_code> exclusive_file_lock::acquire(std::string const& path)
{
    auto descriptor = open(path.c_str(), O_CREAT | O_RDWR | O_CLOEXEC, 0600);
#if defined(__APPLE__)
    if (descriptor < 0)
    {
        return std::unexpected(std::error_code(errno, std::generic_category()));
    }
    close(descriptor);
    std::error_code error;
    auto const database = std::filesystem::canonical(path, error);
    if (error)
    {
        return std::unexpected(error);
    }
    descriptor = open((database.string() + ".server.lock").c_str(), O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0600);
#endif
    if (descriptor < 0)
    {
        return std::unexpected(std::error_code(errno, std::generic_category()));
    }
    if (flock(descriptor, LOCK_EX | LOCK_NB) != 0)
    {
        auto const code = errno;
        close(descriptor);
        return std::unexpected(std::error_code(code, std::generic_category()));
    }
    return exclusive_file_lock(descriptor);
}

exclusive_file_lock::~exclusive_file_lock()
{
    if (handle_ != kClosed)
    {
        close(static_cast<int>(handle_));
    }
}

#endif
