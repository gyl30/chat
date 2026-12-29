#include "sqlite_database.hpp"

#include <sqlite3.h>
#include <QTemporaryDir>
#include <cassert>
#include <iostream>
#include <string>

namespace
{

int compiled_statements(sqlite_database const& db)
{
    int count = 0;
    for (auto* statement = sqlite3_next_stmt(db.native_handle(), nullptr); statement; statement = sqlite3_next_stmt(db.native_handle(), statement))
    {
        ++count;
    }
    return count;
}

auto number(sqlite_statement const& row) { return row.column_int64(0); }

void reuses_compiled_statement(sqlite_database& db)
{
    assert(query_row(db, "SELECT id FROM items WHERE id=?1", number, 1).value() == 1);
    int const before = compiled_statements(db);
    assert(before > 0);
    for (int id = 1; id <= 3; ++id)
    {
        assert(query_row(db, "SELECT id FROM items WHERE id=?1", number, id).value() == id);
    }
    assert(compiled_statements(db) == before);
}

void clears_previous_bindings(sqlite_database& db)
{
    constexpr auto kSql = "SELECT ?1 IS NULL";
    assert(query_row(db, kSql, number, 1).value() == 0);
    auto statement = db.prepare(kSql);
    assert(statement && statement->step().value());
    assert(statement->column_int64(0) == 1);
}

void nests_the_same_query(sqlite_database& db)
{
    constexpr auto kSql = "SELECT id FROM items ORDER BY id";
    int pairs = 0;
    std::int64_t outer_sum = 0;
    assert(for_each_row(
        db,
        kSql,
        [&](sqlite_statement const& outer)
        {
            assert(for_each_row(db, kSql, [&](sqlite_statement const&) { ++pairs; }));
            outer_sum += number(outer);
        }));
    assert(pairs == 9 && outer_sum == 6);
}

void releases_the_read_transaction(sqlite_database& db)
{
    {
        auto statement = db.prepare("SELECT id FROM items");
        assert(statement && statement->step().value());
        assert(sqlite3_txn_state(db.native_handle(), nullptr) == SQLITE_TXN_READ);
    }
    assert(sqlite3_txn_state(db.native_handle(), nullptr) == SQLITE_TXN_NONE);
}

void recovers_after_a_constraint_error(sqlite_database& db)
{
    constexpr auto kSql = "INSERT INTO items(id) VALUES(?1)";
    assert(is_constraint_violation(db.exec(kSql, 1)));
    assert(!db.exec(kSql, 4));
    assert(exec_changed(db, "DELETE FROM items WHERE id=?1", 4).value());
}

void follows_schema_changes(sqlite_database& db)
{
    constexpr auto kSql = "SELECT * FROM changing";
    assert(!db.exec("CREATE TABLE changing(value); INSERT INTO changing VALUES(1)"));
    assert(query_row(db, kSql, number).value() == 1);
    assert(!db.exec("DROP TABLE changing; CREATE TABLE changing(added, value); INSERT INTO changing VALUES(2,1)"));
    assert(query_row(db, kSql, number).value() == 2);
}

void sees_other_connections(sqlite_database& db, std::string const& path)
{
    constexpr auto kSql = "SELECT count(*) FROM items";
    auto writer = sqlite_database::open(path);
    assert(writer && query_row(db, kSql, number).value() == 3);
    assert(!writer->exec("INSERT INTO items(id) VALUES(?1)", 9));
    assert(query_row(db, kSql, number).value() == 4);
    assert(!writer->exec("DELETE FROM items WHERE id=?1", 9));
}

void bounds_distinct_statements(sqlite_database& db)
{
    for (int i = 0; i < 500; ++i)
    {
        assert(query_row(db, "SELECT " + std::to_string(i), number).value() == i);
    }
    assert(compiled_statements(db) <= 64);
}

}

int main()
{
    QTemporaryDir const directory;
    auto const path = directory.filePath("test.sqlite3").toStdString();
    auto db = sqlite_database::open(path);
    assert(db && !db->exec("CREATE TABLE items(id INTEGER PRIMARY KEY); INSERT INTO items VALUES(1),(2),(3)"));
    reuses_compiled_statement(*db);
    clears_previous_bindings(*db);
    nests_the_same_query(*db);
    releases_the_read_transaction(*db);
    recovers_after_a_constraint_error(*db);
    follows_schema_changes(*db);
    sees_other_connections(*db, path);
    bounds_distinct_statements(*db);
    auto moved = std::move(*db);
    reuses_compiled_statement(moved);
    std::cout << "PASS cached statements keep query results, transactions and memory bounded\n";
}
