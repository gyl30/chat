#include "database.hpp"

#include <sqlite3.h>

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
    auto query = database_.prepare(R"SQL(
        SELECT EXISTS(SELECT 1 FROM files)
               OR EXISTS(SELECT 1 FROM attachment_uploads)
               OR EXISTS(SELECT 1 FROM attachment_cleanup),
               COALESCE((
                   SELECT f.object_key FROM files f
                   WHERE NOT EXISTS(SELECT 1 FROM attachment_cleanup c WHERE c.object_key=f.object_key AND c.reserved_at=0)
                   LIMIT 1
               ), '')
    )SQL");
    if (!query)
    {
        return std::unexpected(query.error());
    }
    if (auto row = query->step(); !row)
    {
        return std::unexpected(row.error());
    }
    return attachment_storage{query->column_int64(0) != 0, std::string(query->column_text(1))};
}

sqlite_error database::pause_interrupted_uploads() { return database_.exec("UPDATE attachment_uploads SET state='paused' WHERE state='active'"); }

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

sqlite_error database::queue_error(blocking_worker::unavailable reason)
{
    if (reason == blocking_worker::unavailable::kFull)
    {
        return {SQLITE_BUSY, "database queue is full"};
    }
    return {SQLITE_ABORT, "database is shut down"};
}
