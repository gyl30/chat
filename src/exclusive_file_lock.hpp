#ifndef CHAT_SRC_EXCLUSIVE_FILE_LOCK_HPP
#define CHAT_SRC_EXCLUSIVE_FILE_LOCK_HPP

#include <cstdint>
#include <expected>
#include <string>
#include <system_error>

class exclusive_file_lock
{
   public:
    static std::expected<exclusive_file_lock, std::error_code> acquire(std::string const& path);

    exclusive_file_lock(exclusive_file_lock&& other) noexcept;
    exclusive_file_lock& operator=(exclusive_file_lock&&) = delete;
    exclusive_file_lock(exclusive_file_lock const&) = delete;
    exclusive_file_lock& operator=(exclusive_file_lock const&) = delete;
    ~exclusive_file_lock();

   private:
    explicit exclusive_file_lock(std::intptr_t handle) noexcept : handle_(handle) {}

    std::intptr_t handle_;
};

#endif
