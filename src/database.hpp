#ifndef CHAT_SRC_DATABASE_HPP
#define CHAT_SRC_DATABASE_HPP

#include <array>
#include <expected>
#include <memory>
#include <mutex>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

#include "blocking_worker.hpp"
#include "sqlite_database.hpp"

class database
{
   public:
    using pointer = std::unique_ptr<database>;

    static std::expected<pointer, sqlite_error> open(std::string path);

    database(database const&) = delete;
    database& operator=(database const&) = delete;

    struct attachment_storage
    {
        bool required;
        std::string referenced_object;
    };

    std::expected<attachment_storage, sqlite_error> inspect_attachment_storage();
    sqlite_error pause_interrupted_uploads();

    template <class TFunction>
    auto run(TFunction job) -> boost::capy::task<std::invoke_result_t<TFunction&, sqlite_database&>>
    {
        return writer_.run(
            [this, job = std::move(job)] mutable -> std::invoke_result_t<TFunction&, sqlite_database&>
            {
                if (!database_.is_open())
                {
                    auto reopened = open_connection(path_, sqlite_database::open_mode::kIncrementalVacuum);
                    if (!reopened)
                    {
                        return std::unexpected(std::move(reopened.error()));
                    }
                    database_ = std::move(*reopened);
                }
                return job(database_);
            },
            queue_error);
    }

    template <class TFunction>
    auto read(TFunction job) -> boost::capy::task<std::invoke_result_t<TFunction&, sqlite_database&>>
    {
        return readers_.run(
            [this, job = std::move(job)] mutable -> std::invoke_result_t<TFunction&, sqlite_database&>
            {
                reader_lease lease(*this);
                auto& connection = lease.connection();
                if (!connection.is_open())
                {
                    auto reopened = open_connection(path_, sqlite_database::open_mode::kReadOnly);
                    if (!reopened)
                    {
                        return std::unexpected(std::move(reopened.error()));
                    }
                    connection = std::move(*reopened);
                }
                return job(connection);
            },
            queue_error);
    }

   private:
    static constexpr std::size_t kReaders = 4;

    class reader_lease
    {
       public:
        explicit reader_lease(database& owner);
        reader_lease(reader_lease const&) = delete;
        reader_lease& operator=(reader_lease const&) = delete;
        ~reader_lease();
        sqlite_database& connection() const { return owner_.reader_connections_[index_]; }

       private:
        database& owner_;
        std::size_t index_;
    };

    database(std::string path, sqlite_database connection);
    static std::expected<sqlite_database, sqlite_error> open_connection(std::string const& path, sqlite_database::open_mode mode);
    static sqlite_error queue_error(blocking_worker::unavailable reason);

    std::string path_;
    sqlite_database database_;
    std::array<sqlite_database, kReaders> reader_connections_;
    std::mutex idle_mutex_;
    std::vector<std::size_t> idle_readers_;
    blocking_worker writer_{1024};
    blocking_worker readers_{1024, kReaders};
};

#endif
