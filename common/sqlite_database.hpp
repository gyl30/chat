#ifndef CHAT_COMMON_SQLITE_DATABASE_HPP
#define CHAT_COMMON_SQLITE_DATABASE_HPP

#include <cstddef>
#include <cstdint>
#include <expected>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>
#include <vector>

struct sqlite3;
struct sqlite3_stmt;

struct sqlite_error
{
    int code = 0;
    std::string message;

    explicit operator bool() const noexcept { return code != 0; }
};

struct sqlite3_deleter
{
    void operator()(sqlite3* database) const noexcept;
};

class sqlite_statement_cache;

struct sqlite3_stmt_deleter
{
    sqlite_statement_cache* cache = nullptr;

    void operator()(sqlite3_stmt* statement) const noexcept;
};

class sqlite_statement_cache
{
   public:
    sqlite_statement_cache() { idle_.reserve(kCapacity); }

    sqlite3_stmt* take(std::string_view sql) noexcept;
    void put(sqlite3_stmt* statement) noexcept;

   private:
    static constexpr std::size_t kCapacity = 64;

    struct idle_statement
    {
        std::string_view sql;
        std::unique_ptr<sqlite3_stmt, sqlite3_stmt_deleter> statement;
    };

    std::vector<idle_statement> idle_;
};

class sqlite_statement;

class sqlite_database
{
   public:
    sqlite_database() = default;
    sqlite_database(sqlite_database&& other) noexcept = default;
    sqlite_database& operator=(sqlite_database&& other) noexcept = default;
    sqlite_database(sqlite_database const&) = delete;
    sqlite_database& operator=(sqlite_database const&) = delete;

    enum class open_mode
    {
        kReadWrite,
        kIncrementalVacuum,
        kReadOnly,
    };
    static std::expected<sqlite_database, sqlite_error> open(std::string const& path, open_mode mode = open_mode::kReadWrite);

    [[nodiscard]] sqlite3* native_handle() const noexcept { return database_.get(); }
    [[nodiscard]] bool is_open() const noexcept { return database_ != nullptr; }
    [[nodiscard]] bool in_transaction() const noexcept;

    std::expected<sqlite_statement, sqlite_error> prepare(std::string_view sql);

    template <class... TArgs>
        requires(sizeof...(TArgs) > 0)
    std::expected<sqlite_statement, sqlite_error> prepare(std::string_view sql, TArgs const&... args);

    sqlite_error exec(std::string_view sql);

    template <class... TArgs>
        requires(sizeof...(TArgs) > 0)
    sqlite_error exec(std::string_view sql, TArgs const&... args);

    [[nodiscard]] std::int64_t last_insert_rowid() const noexcept;
    [[nodiscard]] int changes() const noexcept;

   private:
    friend class sqlite_statement;
    friend class sqlite_transaction;

    std::unique_ptr<sqlite3, sqlite3_deleter> database_;
    std::unique_ptr<sqlite_statement_cache> statements_;
};

class sqlite_statement
{
   public:
    sqlite_statement() = default;
    sqlite_statement(sqlite_statement&& other) noexcept = default;
    sqlite_statement& operator=(sqlite_statement&& other) noexcept = default;
    sqlite_statement(sqlite_statement const&) = delete;
    sqlite_statement& operator=(sqlite_statement const&) = delete;

    sqlite_error bind(int index, std::int64_t value);
    sqlite_error bind(int index, std::optional<std::int64_t> value) { return value ? bind(index, *value) : bind_null(index); }
    sqlite_error bind(int index, int value);
    sqlite_error bind(int index, std::string_view value);
    sqlite_error bind_null(int index);
    sqlite_error bind(int index, std::span<const std::byte> value);

    std::expected<bool, sqlite_error> step();

    sqlite_error reset();

    [[nodiscard]] std::int64_t column_int64(int index) const;
    [[nodiscard]] std::string_view column_text(int index) const;
    [[nodiscard]] std::span<const std::byte> column_blob(int index) const;
    [[nodiscard]] bool column_is_null(int index) const;

   private:
    friend class sqlite_database;

    sqlite_statement(sqlite3_stmt* statement, sqlite_statement_cache* cache) noexcept : statement_(statement, sqlite3_stmt_deleter{cache}) {}

    std::unique_ptr<sqlite3_stmt, sqlite3_stmt_deleter> statement_;
};

template <class... TArgs>
    requires(sizeof...(TArgs) > 0)
std::expected<sqlite_statement, sqlite_error> sqlite_database::prepare(std::string_view sql, TArgs const&... args)
{
    auto statement = prepare(sql);
    if (!statement)
    {
        return statement;
    }

    sqlite_error error;
    int index = 0;
    if (((error = statement->bind(++index, args)) || ...))
    {
        return std::unexpected(std::move(error));
    }
    return statement;
}

template <class... TArgs>
    requires(sizeof...(TArgs) > 0)
sqlite_error sqlite_database::exec(std::string_view sql, TArgs const&... args)
{
    auto statement = prepare(sql, args...);
    if (!statement)
    {
        return std::move(statement.error());
    }
    auto done = statement->step();
    return done ? sqlite_error{} : std::move(done.error());
}

bool is_constraint_violation(sqlite_error const& error) noexcept;

template <class... TArgs>
std::expected<bool, sqlite_error> exec_changed(sqlite_database& db, std::string_view sql, TArgs const&... args)
{
    if (auto error = db.exec(sql, args...); error)
    {
        return std::unexpected(std::move(error));
    }
    return db.changes() > 0;
}

template <class... TArgs>
std::expected<bool, sqlite_error> exec_changed_unless_conflict(sqlite_database& db, std::string_view sql, TArgs const&... args)
{
    auto changed = exec_changed(db, sql, args...);
    if (!changed && is_constraint_violation(changed.error()))
    {
        return false;
    }
    return changed;
}

template <class TRead>
using sqlite_row_t = std::invoke_result_t<TRead&, sqlite_statement const&>;

template <class TVisit, class... TArgs>
std::expected<void, sqlite_error> for_each_row(sqlite_database& db, std::string_view sql, TVisit visit, TArgs const&... args)
{
    auto statement = db.prepare(sql, args...);
    if (!statement)
    {
        return std::unexpected(std::move(statement.error()));
    }
    for (;;)
    {
        auto row = statement->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row)
        {
            return {};
        }
        visit(std::as_const(*statement));
    }
}

template <class TRead, class... TArgs>
std::expected<std::vector<sqlite_row_t<TRead>>, sqlite_error> query_rows(sqlite_database& db, std::string_view sql, TRead read, TArgs const&... args)
{
    std::vector<sqlite_row_t<TRead>> rows;
    return for_each_row(db, sql, [&](sqlite_statement const& row) { rows.push_back(read(row)); }, args...).transform([&] { return std::move(rows); });
}

template <class TRead, class... TArgs>
std::expected<std::optional<sqlite_row_t<TRead>>, sqlite_error> query_row(sqlite_database& db, std::string_view sql, TRead read, TArgs const&... args)
{
    auto statement = db.prepare(sql, args...);
    if (!statement)
    {
        return std::unexpected(std::move(statement.error()));
    }
    auto row = statement->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    if (!*row)
    {
        return std::nullopt;
    }
    auto value = read(std::as_const(*statement));
    if (auto done = statement->step(); !done)
    {
        return std::unexpected(std::move(done.error()));
    }
    return value;
}

template <class... TArgs>
std::expected<bool, sqlite_error> row_exists(sqlite_database& db, std::string_view sql, TArgs const&... args)
{
    return query_row(db, sql, [](sqlite_statement const&) { return true; }, args...).transform([](auto const& row) { return row.has_value(); });
}

class sqlite_transaction
{
   public:
    sqlite_transaction(sqlite_transaction&& other) noexcept;
    sqlite_transaction(sqlite_transaction const&) = delete;
    sqlite_transaction& operator=(sqlite_transaction const&) = delete;
    ~sqlite_transaction();

    static std::expected<sqlite_transaction, sqlite_error> begin_read(sqlite_database& database);

    static std::expected<sqlite_transaction, sqlite_error> begin_immediate(sqlite_database& database);

    sqlite_error commit();

   private:
    sqlite_transaction(sqlite_database* database, bool nested) noexcept : database_(database), nested_(nested) {}
    static std::expected<sqlite_transaction, sqlite_error> begin(sqlite_database& database, std::string_view statement);
    void rollback();

    sqlite_database* database_ = nullptr;
    bool nested_ = false;
};

#endif
