#include "database.hpp"

#include <sqlite3.h>

#include <algorithm>
#include <cstddef>

#include "schema.hpp"
#include "archive_reader.hpp"

std::expected<sqlite_database, sqlite_error> database::open_connection(std::string const& path, sqlite_database::open_mode mode)
{
    auto db = sqlite_database::open(path, mode);
    if (db)
    {
        if (auto error = register_archive_reader(*db); error)
        {
            return std::unexpected(error);
        }
    }
    return db;
}

std::expected<database::pointer, sqlite_error> database::open(std::string path)
{
    auto opened = open_connection(path, sqlite_database::open_mode::kIncrementalVacuum);
    if (!opened)
    {
        return std::unexpected(std::move(opened.error()));
    }
    if (auto error = initialize_schema(*opened); error)
    {
        return std::unexpected(std::move(error));
    }
    return pointer(new database(std::move(path), std::move(*opened)));
}

std::expected<database::attachment_storage, sqlite_error> database::inspect_attachment_storage()
{
    return query_row(database_,
                     R"SQL(
        SELECT EXISTS(SELECT 1 FROM files)
               OR EXISTS(SELECT 1 FROM attachment_uploads)
               OR EXISTS(SELECT 1 FROM attachment_cleanup),
               COALESCE((
                   SELECT f.object_key FROM files f
                   WHERE NOT EXISTS(SELECT 1 FROM attachment_cleanup c WHERE c.object_key=f.object_key AND c.reserved_at=0)
                   LIMIT 1
               ), '')
    )SQL",
                     [](sqlite_statement const& row) { return attachment_storage{row.column_int64(0) != 0, std::string(row.column_text(1))}; })
        .transform([](auto storage) { return std::move(storage).value_or(attachment_storage{}); });
}

sqlite_error database::pause_interrupted_uploads()
{
    return database_.exec("UPDATE attachment_uploads SET state=CASE WHEN device='channel-publish' THEN 'discarding' ELSE 'paused' END "
                          "WHERE state='active'");
}

database::database(std::string path, sqlite_database connection) : path_(std::move(path)), database_(std::move(connection))
{
    for (std::size_t index = kReaders; index > 0; --index)
    {
        idle_readers_.push_back(index - 1);
    }
}

database::reader_lease::reader_lease(database& owner) : owner_(owner)
{
    std::lock_guard lock(owner_.idle_mutex_);
    index_ = owner_.idle_readers_.back();
    owner_.idle_readers_.pop_back();
}

database::reader_lease::~reader_lease()
{
    std::lock_guard lock(owner_.idle_mutex_);
    owner_.idle_readers_.push_back(index_);
}

std::optional<blocking_worker::unavailable> database::enqueue_write(pending_write& write)
{
    std::lock_guard lock(pending_mutex_);
    if (pending_writes_.size() >= kMaxPendingWrites)
    {
        return blocking_worker::unavailable::kFull;
    }
    if (!writing_)
    {
        if (auto const error = writer_.enqueue([this] { write_pending(); }))
        {
            return error;
        }
        writing_ = true;
    }
    pending_writes_.push_back(&write);
    return std::nullopt;
}

void database::write_pending()
{
    for (;;)
    {
        std::vector<pending_write*> writes;
        {
            std::lock_guard lock(pending_mutex_);
            auto const end = pending_writes_.begin() + static_cast<std::ptrdiff_t>(std::min(pending_writes_.size(), kMaxGroupedWrites));
            writes.assign(pending_writes_.begin(), end);
            pending_writes_.erase(pending_writes_.begin(), end);
            if (writes.empty())
            {
                writing_ = false;
                return;
            }
        }
        for (std::span remaining(writes); !remaining.empty();)
        {
            remaining = execute_group(remaining);
        }
    }
}

std::span<database::pending_write*> database::execute_group(std::span<pending_write*> writes)
{
    auto const finish = [writes](std::size_t count, sqlite_error const& error)
    {
        for (auto* write : writes.first(count))
        {
            if (error)
            {
                write->fail(error);
            }
            write->resume();
        }
        return writes.subspan(count);
    };
    if (!database_.is_open())
    {
        auto reopened = open_connection(path_, sqlite_database::open_mode::kIncrementalVacuum);
        if (!reopened)
        {
            return finish(writes.size(), reopened.error());
        }
        database_ = std::move(*reopened);
    }
    if (writes.size() == 1)
    {
        writes.front()->execute(database_);
        return finish(1, {});
    }
    auto group = sqlite_transaction::begin_immediate(database_);
    if (!group)
    {
        return finish(writes.size(), group.error());
    }
    auto const execute = [this](pending_write& write) -> sqlite_error
    {
        auto savepoint = sqlite_transaction::begin_immediate(database_);
        if (!savepoint)
        {
            return savepoint.error();
        }
        write.execute(database_);
        return savepoint->commit();
    };
    for (std::size_t index = 0; index < writes.size(); ++index)
    {
        auto const error = execute(*writes[index]);
        if (error)
        {
            writes[index]->fail(error);
        }
        if (!database_.in_transaction())
        {
            return finish(index + 1, error);
        }
    }
    return finish(writes.size(), group->commit());
}

sqlite_error database::queue_error(blocking_worker::unavailable reason)
{
    if (reason == blocking_worker::unavailable::kFull)
    {
        return {SQLITE_BUSY, "database queue is full"};
    }
    return {SQLITE_ABORT, "database is shut down"};
}
