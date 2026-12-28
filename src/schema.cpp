#include <cstdint>
#include <expected>
#include <iterator>
#include <optional>
#include <string>
#include <string_view>
#include <sqlite3.h>

#include "schema.hpp"
#include "server_sql.hpp"

namespace
{

sqlite_error add_account_deletion(sqlite_database& database)
{
    auto legacy_users = row_exists(database, "SELECT 1 WHERE NOT EXISTS(SELECT 1 FROM pragma_table_info('users') WHERE name='deleted_at')");
    if (!legacy_users)
    {
        return legacy_users.error();
    }
    if (*legacy_users)
    {
        if (auto error = database.exec("ALTER TABLE users ADD COLUMN deleted_at INTEGER"); error)
        {
            return error;
        }
    }
    return database.exec("DROP VIEW IF EXISTS listed_conversation_members");
}

sqlite_error add_voice_files(sqlite_database& database) { return database.exec(kRebuildFiles); }

sqlite_error index_attachments_by_conversation(sqlite_database& database) { return database.exec(kIndexAttachmentsByConversation); }

sqlite_error add_channels(sqlite_database& database)
{
    if (auto error = database.exec(kPrepareChannels); error)
    {
        return error;
    }
    if (auto error = database.exec(kSchema); error)
    {
        return error;
    }
    return database.exec(kRestoreChannels);
}

struct migration
{
    sqlite_error (*apply)(sqlite_database&);
    bool rebuilds_tables;
};

constexpr migration kMigrations[] = {
    {add_account_deletion, false},
    {add_voice_files, true},
    {index_attachments_by_conversation, true},
    {add_channels, true},
};
constexpr std::int64_t kSchemaVersion = std::size(kMigrations);

std::expected<std::int64_t, sqlite_error> schema_version(sqlite_database& database)
{
    return query_row(database, "PRAGMA user_version", [](sqlite_statement const& row) { return row.column_int64(0); })
        .transform([](std::optional<std::int64_t> version) { return version.value_or(0); });
}

sqlite_error set_schema_version(sqlite_database& database, std::int64_t version)
{
    return database.exec("PRAGMA user_version=" + std::to_string(version));
}

sqlite_error reject_legacy_group_files(sqlite_database& database)
{
    auto found = row_exists(database, "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='conversation_files'");
    if (!found)
    {
        return found.error();
    }
    if (*found)
    {
        return {SQLITE_SCHEMA, "Legacy group files require offline migration (ops/retire_group_files_server.sql)"};
    }
    return {};
}

sqlite_error run_migration(sqlite_database& database, std::int64_t version)
{
    auto const& step = kMigrations[version];
    if (step.rebuilds_tables)
    {
        if (auto error = database.exec("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON"); error)
        {
            return error;
        }
    }
    auto applied = [&]() -> sqlite_error
    {
        auto transaction = sqlite_transaction::begin_immediate(database);
        if (!transaction)
        {
            return transaction.error();
        }
        if (auto error = step.apply(database); error)
        {
            return error;
        }
        auto violation = row_exists(database, "SELECT 1 FROM pragma_foreign_key_check");
        if (!violation)
        {
            return violation.error();
        }
        if (*violation)
        {
            return {SQLITE_CONSTRAINT, "Schema migration " + std::to_string(version + 1) + " left dangling foreign keys"};
        }
        if (auto error = set_schema_version(database, version + 1); error)
        {
            return error;
        }
        return transaction->commit();
    }();
    if (!step.rebuilds_tables)
    {
        return applied;
    }
    auto restored = database.exec("PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON");
    return applied ? applied : restored;
}
}

sqlite_error initialize_schema(sqlite_database& database)
{
    auto version = schema_version(database);
    if (!version)
    {
        return version.error();
    }
    if (*version > kSchemaVersion)
    {
        return {SQLITE_SCHEMA, "Database schema version " + std::to_string(*version) + " is newer than this server"};
    }
    auto existing = row_exists(database, "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='users'");
    if (!existing)
    {
        return existing.error();
    }
    if (*existing)
    {
        if (auto error = reject_legacy_group_files(database); error)
        {
            return error;
        }
        for (auto step = *version; step < kSchemaVersion; ++step)
        {
            if (auto error = run_migration(database, step); error)
            {
                return error;
            }
        }
    }
    auto transaction = sqlite_transaction::begin_immediate(database);
    if (!transaction)
    {
        return transaction.error();
    }
    if (auto error = database.exec(kSchema); error)
    {
        return error;
    }
    if (auto error = set_schema_version(database, kSchemaVersion); error)
    {
        return error;
    }
    return transaction->commit();
}
