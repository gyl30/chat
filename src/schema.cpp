#include <cstdint>
#include <optional>
#include <string>
#include <sqlite3.h>

#include "schema.hpp"
#include "server_sql.hpp"

namespace
{

constexpr std::int64_t kSchemaVersion = 5;
constexpr std::int64_t kUpgradableVersion = 4;

}

sqlite_error initialize_schema(sqlite_database& database)
{
    auto transaction = sqlite_transaction::begin_immediate(database);
    if (!transaction)
    {
        return transaction.error();
    }
    auto version = query_row(database, "PRAGMA user_version", [](sqlite_statement const& row) { return row.column_int64(0); });
    if (!version)
    {
        return version.error();
    }
    auto populated = row_exists(database, "SELECT 1 FROM sqlite_schema");
    if (!populated)
    {
        return populated.error();
    }
    auto const current = version->value_or(0);
    bool const upgrading = current == kUpgradableVersion;
    if (!upgrading && current != kSchemaVersion && (current != 0 || *populated))
    {
        return {SQLITE_SCHEMA, "Unsupported database schema version " + std::to_string(current)};
    }
    if (upgrading)
    {
        if (auto error = database.exec(kPrepareRevisions); error)
        {
            return error;
        }
    }
    if (auto error = database.exec(kSchema); error)
    {
        return error;
    }
    if (upgrading)
    {
        if (auto error = database.exec(kRestoreRevisions); error)
        {
            return error;
        }
    }
    if (auto error = database.exec("PRAGMA user_version=" + std::to_string(kSchemaVersion)); error)
    {
        return error;
    }
    return transaction->commit();
}
