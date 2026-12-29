#ifndef CHAT_SRC_DATABASE_HPP
#define CHAT_SRC_DATABASE_HPP

#include <array>
#include <coroutine>
#include <deque>
#include <expected>
#include <memory>
#include <mutex>
#include <optional>
#include <span>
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
        co_return co_await write_operation<TFunction>(*this, job);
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
    static constexpr std::size_t kMaxPendingWrites = 1024;
    static constexpr std::size_t kMaxGroupedWrites = 64;

    class pending_write
    {
       public:
        virtual void execute(sqlite_database& connection) = 0;
        virtual void fail(sqlite_error const& error) = 0;
        virtual void resume() = 0;

       protected:
        ~pending_write() = default;
    };

    template <class TFunction>
    class write_operation final : public pending_write
    {
       public:
        using result_type = std::invoke_result_t<TFunction&, sqlite_database&>;

        write_operation(database& owner, TFunction& job) : owner_(owner), job_(job) {}

        bool await_ready() const noexcept { return false; }

        std::coroutine_handle<> await_suspend(std::coroutine_handle<> handle, boost::capy::io_env const* environment)
        {
            executor_ = environment->executor;
            continuation_.h = handle;
            if (auto const error = owner_.enqueue_write(*this))
            {
                fail(queue_error(*error));
                return handle;
            }
            return std::noop_coroutine();
        }

        result_type await_resume() { return std::move(*result_); }

        void execute(sqlite_database& connection) override { result_.emplace(job_(connection)); }

        void fail(sqlite_error const& error) override
        {
            if (!result_ || *result_)
            {
                result_.emplace(std::unexpected(error));
            }
        }

        void resume() override { executor_.post(continuation_); }

       private:
        database& owner_;
        TFunction& job_;
        std::optional<result_type> result_;
        boost::capy::continuation continuation_;
        boost::capy::executor_ref executor_;
    };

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
    std::optional<blocking_worker::unavailable> enqueue_write(pending_write& write);
    void write_pending();
    std::span<pending_write*> execute_group(std::span<pending_write*> writes);

    std::string path_;
    sqlite_database database_;
    std::array<sqlite_database, kReaders> reader_connections_;
    std::mutex idle_mutex_;
    std::vector<std::size_t> idle_readers_;
    std::mutex pending_mutex_;
    std::deque<pending_write*> pending_writes_;
    bool writing_ = false;
    blocking_worker writer_{1};
    blocking_worker readers_{1024, kReaders};
};

#endif
