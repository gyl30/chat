#include <sqlite3.h>
#include <spdlog/spdlog.h>
#include <utf8proc.h>

#include <algorithm>
#include <bitset>
#include <cstdint>
#include <format>
#include <iterator>
#include <optional>
#include <string_view>
#include <utility>
#include <vector>

#include <boost/locale/utf.hpp>

#include "sqlite_database.hpp"

namespace
{

sqlite_error make_error(sqlite3* database, int code)
{
    sqlite_error result;
    result.code = code;
    if (database)
    {
        char const* message = sqlite3_errmsg(database);
        result.message = message ? message : sqlite3_errstr(code);
        int const extended = sqlite3_extended_errcode(database);
        if (extended != 0)
        {
            result.code = extended;
        }
    }
    else
    {
        result.message = sqlite3_errstr(code);
    }
    return result;
}

sqlite_error make_error(sqlite3_stmt* statement)
{
    sqlite3* database = statement ? sqlite3_db_handle(statement) : nullptr;
    int code = statement ? sqlite3_errcode(database) : SQLITE_MISUSE;
    return make_error(database, code);
}

bool has_unresolved_foreign_keys(sqlite3* database)
{
    int unresolved = 0;
    int highest = 0;
    sqlite3_db_status(database, SQLITE_DBSTATUS_DEFERRED_FKS, &unresolved, &highest, 0);
    return unresolved != 0;
}

std::optional<std::string_view> lowercase(std::string_view input, std::string& lowered)
{
    auto const* text = input.data();
    auto const* end = text + input.size();
    auto const* unchanged = text;
    while (text != end)
    {
        auto const* character = text;
        auto const byte = static_cast<unsigned char>(*text);
        auto const value = byte < 0x80 ? static_cast<unsigned char>(*text++) : boost::locale::utf::utf_traits<char>::decode(text, end);
        if (value > 0x10ffff)
        {
            return std::nullopt;
        }
        auto const lower = static_cast<unsigned>(utf8proc_tolower(static_cast<utf8proc_int32_t>(value)));
        if (lower == value)
        {
            continue;
        }
        if (unchanged == input.data())
        {
            lowered.reserve(input.size());
        }
        lowered.append(unchanged, character);
        utf8proc_uint8_t encoded[4];
        auto const length = utf8proc_encode_char(static_cast<utf8proc_int32_t>(lower), encoded);
        lowered.append(reinterpret_cast<char const*>(encoded), length);
        unchanged = text;
    }
    if (unchanged == input.data())
    {
        return input;
    }
    lowered.append(unchanged, end);
    return lowered;
}

std::optional<std::string_view> sql_text(sqlite3_value* value)
{
    auto const* text = reinterpret_cast<char const*>(sqlite3_value_text(value));
    return text ? std::optional(std::string_view(text, sqlite3_value_bytes(value))) : std::nullopt;
}

void unicode_lower(sqlite3_context* context, int, sqlite3_value** arguments)
{
    auto const input = sql_text(arguments[0]);
    if (input)
    {
        std::string buffer;
        if (auto const lowered = lowercase(*input, buffer))
        {
            sqlite3_result_text64(context, lowered->data(), lowered->size(), SQLITE_TRANSIENT, SQLITE_UTF8);
        }
    }
}

void search_tokens(sqlite3_context* context, int, sqlite3_value** arguments)
{
    auto const input = sql_text(arguments[0]);
    if (!input)
    {
        return;
    }
    std::string buffer;
    auto const lowered = lowercase(*input, buffer).value_or(std::string_view{});
    std::vector<std::uint64_t> pairs;
    pairs.reserve(lowered.size());
    std::uint64_t previous = 0;
    for (auto const *text = lowered.data(), *const begin = text, *const end = text + lowered.size(); text != end;)
    {
        bool const first = text == begin;
        auto const codepoint = boost::locale::utf::utf_traits<char>::decode(text, end);
        if (!first)
        {
            pairs.push_back(previous << 32 | codepoint);
        }
        previous = codepoint;
    }
    std::ranges::sort(pairs);
    auto const repeated = std::ranges::unique(pairs);
    std::string tokens;
    tokens.reserve(pairs.size() * 10);
    for (auto const pair : std::ranges::subrange(pairs.begin(), repeated.begin()))
    {
        std::format_to(std::back_inserter(tokens), "{}{:x}x{:x}", tokens.empty() ? "" : " ", pair >> 32, pair & 0xffffffff);
    }
    sqlite3_result_text64(context, tokens.data(), tokens.size(), SQLITE_TRANSIENT, SQLITE_UTF8);
}

bool ascii_digit(char value) { return value >= '0' && value <= '9'; }

int natural_collation(void*, int left_size, void const* left_data, int right_size, void const* right_data)
{
    std::string_view const left_raw(static_cast<char const*>(left_data), static_cast<std::size_t>(left_size));
    std::string_view const right_raw(static_cast<char const*>(right_data), static_cast<std::size_t>(right_size));
    std::string left_buffer;
    std::string right_buffer;
    auto const left = lowercase(left_raw, left_buffer).value_or(left_raw);
    auto const right = lowercase(right_raw, right_buffer).value_or(right_raw);
    std::size_t i = 0;
    std::size_t j = 0;
    while (i < left.size() && j < right.size())
    {
        if (ascii_digit(left[i]) && ascii_digit(right[j]))
        {
            while (i < left.size() && left[i] == '0')
            {
                ++i;
            }
            while (j < right.size() && right[j] == '0')
            {
                ++j;
            }
            auto left_end = i;
            while (left_end < left.size() && ascii_digit(left[left_end]))
            {
                ++left_end;
            }
            auto right_end = j;
            while (right_end < right.size() && ascii_digit(right[right_end]))
            {
                ++right_end;
            }
            if (left_end - i != right_end - j)
            {
                return left_end - i < right_end - j ? -1 : 1;
            }
            if (auto const order = left.substr(i, left_end - i).compare(right.substr(j, right_end - j)); order != 0)
            {
                return order < 0 ? -1 : 1;
            }
            i = left_end;
            j = right_end;
            continue;
        }
        if (left[i] != right[j])
        {
            return static_cast<unsigned char>(left[i]) < static_cast<unsigned char>(right[j]) ? -1 : 1;
        }
        ++i;
        ++j;
    }
    if (i < left.size() || j < right.size())
    {
        return i < left.size() ? 1 : -1;
    }
    auto const order = left_raw.compare(right_raw);
    return order < 0 ? -1 : order > 0 ? 1 : 0;
}

void search_literal(sqlite3_context* context, int, sqlite3_value** arguments)
{
    static auto const case_targets = []
    {
        std::bitset<0x110000> targets;
        for (utf8proc_int32_t codepoint = 0; codepoint < 0x110000; ++codepoint)
        {
            auto const lower = utf8proc_tolower(codepoint);
            if (lower != codepoint)
            {
                targets.set(lower);
            }
        }
        return targets;
    }();
    auto const needle = sql_text(arguments[0]);
    if (!needle)
    {
        return;
    }
    auto const* begin = needle->data();
    auto const* position = begin;
    auto const* end = position + needle->size();
    std::string_view longest(begin, 0);
    while (position != end)
    {
        auto const codepoint = boost::locale::utf::utf_traits<char>::decode(position, end);
        if (codepoint > 0x10ffff || case_targets.test(codepoint))
        {
            begin = position;
            continue;
        }
        if (auto const size = static_cast<std::size_t>(position - begin); size > longest.size())
        {
            longest = {begin, size};
        }
    }
    sqlite3_result_text64(context, longest.data(), longest.size(), SQLITE_TRANSIENT, SQLITE_UTF8);
}

void search_contains(sqlite3_context* context, int, sqlite3_value** arguments)
{
    auto const body = sql_text(arguments[0]);
    auto const needle = sql_text(arguments[1]);
    auto const literal = sql_text(arguments[2]);
    if (body && needle && literal && body->contains(*literal))
    {
        std::string buffer;
        auto const lower = lowercase(*body, buffer);
        sqlite3_result_int(context, lower && lower->contains(*needle));
    }
    else
    {
        sqlite3_result_int(context, 0);
    }
}

}

void sqlite3_deleter::operator()(sqlite3* database) const noexcept
{
    if (database)
    {
        sqlite3_close_v2(database);
    }
}

void sqlite3_stmt_deleter::operator()(sqlite3_stmt* statement) const noexcept
{
    if (cache)
    {
        cache->put(statement);
    }
    else
    {
        sqlite3_finalize(statement);
    }
}

sqlite3_stmt* sqlite_statement_cache::take(std::string_view sql) noexcept
{
    auto const found = std::ranges::find(idle_, sql, &idle_statement::sql);
    if (found == idle_.end())
    {
        return nullptr;
    }
    auto* statement = found->statement.release();
    idle_.erase(found);
    return statement;
}

void sqlite_statement_cache::put(sqlite3_stmt* statement) noexcept
{
    sqlite3_reset(statement);
    sqlite3_clear_bindings(statement);
    if (idle_.size() == kCapacity)
    {
        idle_.erase(idle_.begin());
    }
    idle_.emplace_back(sqlite3_sql(statement), std::unique_ptr<sqlite3_stmt, sqlite3_stmt_deleter>(statement));
}

std::expected<sqlite_database, sqlite_error> sqlite_database::open(std::string const& path, open_mode access)
{
    sqlite_database result;
    sqlite3* handle = nullptr;
    int const flags = access == open_mode::kReadOnly ? SQLITE_OPEN_READONLY : SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE;
    int const status = sqlite3_open_v2(path.c_str(), &handle, flags | SQLITE_OPEN_FULLMUTEX, nullptr);
    result.database_.reset(handle);
    if (status != SQLITE_OK)
    {
        return std::unexpected(make_error(handle, status));
    }

    result.statements_ = std::make_unique<sqlite_statement_cache>();
    sqlite3_extended_result_codes(handle, 1);
    struct sql_function
    {
        char const* name;
        int arguments;
        void (*callback)(sqlite3_context*, int, sqlite3_value**);
    };
    for (auto const& function : {sql_function{"chat_lower", 1, unicode_lower},
                                 sql_function{"chat_search_tokens", 1, search_tokens},
                                 sql_function{"chat_search_literal", 1, search_literal},
                                 sql_function{"chat_search_contains", 3, search_contains}})
    {
        auto const code = sqlite3_create_function_v2(
            handle, function.name, function.arguments, SQLITE_UTF8 | SQLITE_DETERMINISTIC, nullptr, function.callback, nullptr, nullptr, nullptr);
        if (code != SQLITE_OK)
        {
            return std::unexpected(make_error(handle, code));
        }
    }
    if (auto const code = sqlite3_create_collation_v2(handle, "chat_natural", SQLITE_UTF8, nullptr, natural_collation, nullptr); code != SQLITE_OK)
    {
        return std::unexpected(make_error(handle, code));
    }

    if (access == open_mode::kIncrementalVacuum)
    {
        if (auto error = result.exec("PRAGMA auto_vacuum=INCREMENTAL"); error)
        {
            return std::unexpected(std::move(error));
        }
    }
    if (auto error = result.exec("PRAGMA foreign_keys=ON"); error)
    {
        return std::unexpected(std::move(error));
    }
    if (int const code = sqlite3_busy_timeout(handle, 5000); code != SQLITE_OK)
    {
        return std::unexpected(make_error(handle, code));
    }
    if (access == open_mode::kReadOnly)
    {
        return result;
    }
    {
        auto mode = result.prepare("PRAGMA journal_mode=WAL");
        if (!mode)
        {
            return std::unexpected(std::move(mode.error()));
        }
        auto row = mode->step();
        if (!row)
        {
            return std::unexpected(std::move(row.error()));
        }
        if (!*row || mode->column_text(0) != "wal")
        {
            return std::unexpected(sqlite_error{SQLITE_ERROR, "SQLite WAL mode is unavailable"});
        }
    }
    auto foreign_keys = result.prepare("PRAGMA foreign_keys");
    if (!foreign_keys)
    {
        return std::unexpected(std::move(foreign_keys.error()));
    }
    auto row = foreign_keys->step();
    if (!row)
    {
        return std::unexpected(std::move(row.error()));
    }
    if (!*row || foreign_keys->column_int64(0) != 1)
    {
        return std::unexpected(sqlite_error{SQLITE_ERROR, "SQLite foreign key enforcement is unavailable"});
    }
    if (auto error = result.exec("PRAGMA synchronous=FULL"); error)
    {
        return std::unexpected(std::move(error));
    }
    return result;
}

std::expected<sqlite_statement, sqlite_error> sqlite_database::prepare(std::string_view sql)
{
    if (!database_)
    {
        return std::unexpected(sqlite_error{SQLITE_MISUSE, "database is not open"});
    }

    if (auto* cached = statements_->take(sql))
    {
        return sqlite_statement(cached, statements_.get());
    }

    sqlite3_stmt* statement = nullptr;
    int const status = sqlite3_prepare_v3(database_.get(), sql.data(), static_cast<int>(sql.size()), SQLITE_PREPARE_PERSISTENT, &statement, nullptr);
    if (status != SQLITE_OK)
    {
        return std::unexpected(make_error(database_.get(), status));
    }
    if (!statement)
    {
        return std::unexpected(sqlite_error{SQLITE_ERROR, "statement is empty"});
    }
    return sqlite_statement(statement, statements_.get());
}

sqlite_error sqlite_database::exec(std::string_view sql)
{
    if (!database_)
    {
        return {SQLITE_MISUSE, "database is not open"};
    }

    char* message = nullptr;
    std::string text(sql);
    int const status = sqlite3_exec(database_.get(), text.c_str(), nullptr, nullptr, &message);
    if (status != SQLITE_OK)
    {
        sqlite_error error;
        error.code = sqlite3_extended_errcode(database_.get());
        if (error.code == 0)
        {
            error.code = status;
        }
        error.message = message ? message : sqlite3_errstr(status);
        sqlite3_free(message);
        return error;
    }
    sqlite3_free(message);
    return {};
}

bool sqlite_database::in_transaction() const noexcept { return database_ && !sqlite3_get_autocommit(database_.get()); }

std::int64_t sqlite_database::last_insert_rowid() const noexcept { return database_ ? sqlite3_last_insert_rowid(database_.get()) : 0; }

int sqlite_database::changes() const noexcept { return database_ ? sqlite3_changes(database_.get()) : 0; }

sqlite_error sqlite_statement::bind(int index, std::int64_t value)
{
    int const status = sqlite3_bind_int64(statement_.get(), index, value);
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

sqlite_error sqlite_statement::bind(int index, int value)
{
    int const status = sqlite3_bind_int(statement_.get(), index, value);
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

sqlite_error sqlite_statement::bind(int index, std::string_view value)
{
    int const status = sqlite3_bind_text64(statement_.get(), index, value.empty() ? "" : value.data(), value.size(), SQLITE_TRANSIENT, SQLITE_UTF8);
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

sqlite_error sqlite_statement::bind_null(int index)
{
    int const status = sqlite3_bind_null(statement_.get(), index);
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

sqlite_error sqlite_statement::bind(int index, std::span<const std::byte> value)
{
    int const status = value.empty() ? sqlite3_bind_zeroblob(statement_.get(), index, 0)
                                     : sqlite3_bind_blob64(statement_.get(), index, value.data(), value.size(), SQLITE_TRANSIENT);
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

std::expected<bool, sqlite_error> sqlite_statement::step()
{
    int const status = sqlite3_step(statement_.get());
    if (status == SQLITE_ROW)
    {
        return true;
    }
    if (status == SQLITE_DONE)
    {
        return false;
    }
    return std::unexpected(make_error(statement_.get()));
}

sqlite_error sqlite_statement::reset()
{
    int const status = sqlite3_reset(statement_.get());
    return status == SQLITE_OK ? sqlite_error{} : make_error(statement_.get());
}

std::int64_t sqlite_statement::column_int64(int index) const { return sqlite3_column_int64(statement_.get(), index); }

std::string_view sqlite_statement::column_text(int index) const
{
    auto const* text = reinterpret_cast<char const*>(sqlite3_column_text(statement_.get(), index));
    int const size = sqlite3_column_bytes(statement_.get(), index);
    return text ? std::string_view(text, static_cast<std::size_t>(size)) : std::string_view{};
}

std::span<const std::byte> sqlite_statement::column_blob(int index) const
{
    auto const* data = static_cast<std::byte const*>(sqlite3_column_blob(statement_.get(), index));
    int const size = sqlite3_column_bytes(statement_.get(), index);
    return data ? std::span<const std::byte>(data, static_cast<std::size_t>(size)) : std::span<const std::byte>{};
}

bool sqlite_statement::column_is_null(int index) const { return sqlite3_column_type(statement_.get(), index) == SQLITE_NULL; }

sqlite_transaction::sqlite_transaction(sqlite_transaction&& other) noexcept
    : database_(std::exchange(other.database_, nullptr)), nested_(other.nested_)
{
}

sqlite_transaction::~sqlite_transaction() { rollback(); }

std::expected<sqlite_transaction, sqlite_error> sqlite_transaction::begin(sqlite_database& database, std::string_view statement)
{
    bool const nested = database.in_transaction();
    if (auto error = database.exec(nested ? "SAVEPOINT nested" : statement); error)
    {
        return std::unexpected(std::move(error));
    }
    return sqlite_transaction(&database, nested);
}

std::expected<sqlite_transaction, sqlite_error> sqlite_transaction::begin_read(sqlite_database& database) { return begin(database, "BEGIN"); }

std::expected<sqlite_transaction, sqlite_error> sqlite_transaction::begin_immediate(sqlite_database& database)
{
    return begin(database, "BEGIN IMMEDIATE");
}

sqlite_error sqlite_transaction::commit()
{
    if (!database_)
    {
        return {SQLITE_MISUSE, "transaction is not active"};
    }
    if (nested_ && has_unresolved_foreign_keys(database_->native_handle()))
    {
        return {SQLITE_CONSTRAINT_FOREIGNKEY, "FOREIGN KEY constraint failed"};
    }
    auto error = database_->exec(nested_ ? "RELEASE nested" : "COMMIT");
    if (!error)
    {
        database_ = nullptr;
    }
    return error;
}

void sqlite_transaction::rollback()
{
    auto* const db = std::exchange(database_, nullptr);
    if (!db || !db->in_transaction())
    {
        return;
    }
    if (auto error = db->exec(nested_ ? "ROLLBACK TO nested; RELEASE nested" : "ROLLBACK"); error)
    {
        if (db->in_transaction())
        {
            db->database_.reset();
        }
        spdlog::warn("SQLite rollback failed ({})", error.code);
    }
}

bool is_constraint_violation(sqlite_error const& error) noexcept { return (error.code & 0xff) == SQLITE_CONSTRAINT; }
