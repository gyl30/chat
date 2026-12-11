#include "exclusive_file_lock.hpp"

#include <cstdint>
#include <utility>

#if defined(_WIN32)
#include <windows.h>
#else
#include <cerrno>
#include <fcntl.h>
#include <sys/file.h>
#include <unistd.h>
#endif

#if defined(_WIN32)

std::expected<exclusive_file_lock, std::error_code> exclusive_file_lock::acquire(std::string const& path)
{
    auto const handle = CreateFileA(
        path.c_str(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (handle == INVALID_HANDLE_VALUE)
    {
        return std::unexpected(std::error_code(static_cast<int>(GetLastError()), std::system_category()));
    }
    OVERLAPPED region{};
    region.Offset = 0;
    region.OffsetHigh = 0x100;
    if (!LockFileEx(handle, LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY, 0, 1, 0, &region))
    {
        auto const code = static_cast<int>(GetLastError());
        CloseHandle(handle);
        return std::unexpected(std::error_code(code, std::system_category()));
    }
    return exclusive_file_lock(handle);
}

exclusive_file_lock::exclusive_file_lock(exclusive_file_lock&& other) noexcept : handle_(std::exchange(other.handle_, nullptr)) {}

exclusive_file_lock::~exclusive_file_lock()
{
    if (handle_)
    {
        CloseHandle(handle_);
    }
}

#else

std::expected<exclusive_file_lock, std::error_code> exclusive_file_lock::acquire(std::string const& path)
{
    auto const descriptor = open(path.c_str(), O_CREAT | O_RDWR | O_CLOEXEC, 0600);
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
    return exclusive_file_lock(reinterpret_cast<void*>(static_cast<std::intptr_t>(descriptor) + 1));
}

exclusive_file_lock::exclusive_file_lock(exclusive_file_lock&& other) noexcept : handle_(std::exchange(other.handle_, nullptr)) {}

exclusive_file_lock::~exclusive_file_lock()
{
    if (handle_)
    {
        close(static_cast<int>(reinterpret_cast<std::intptr_t>(handle_) - 1));
    }
}

#endif
