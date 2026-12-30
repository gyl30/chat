#include "local_account.hpp"

#include <utility>

namespace chat::detail
{
std::optional<saved_login> find_login(sqlite_database& journal, std::string const& username)
{
    if (!journal.is_open())
    {
        return std::nullopt;
    }
    return query_row(
               journal,
               "SELECT token,user FROM login_credentials WHERE username=?",
               [](sqlite_statement const& row) { return saved_login{std::string(row.column_text(0)), row.column_int64(1)}; },
               username)
        .value_or(std::nullopt);
}

sqlite_error save_login(sqlite_database& journal, std::string const& username, saved_login const& login)
{
    if (!journal.is_open())
    {
        return {};
    }
    return journal.exec(R"SQL(INSERT INTO login_credentials(username,token,user) VALUES(?,?,?)
            ON CONFLICT(username) DO UPDATE SET token=excluded.token,user=excluded.user WHERE token<>excluded.token OR user<>excluded.user)SQL",
                        username,
                        login.token,
                        login.user);
}

sqlite_error erase_local_account(sqlite_database& journal, std::int64_t user)
{
    if (!journal.is_open() || user <= 0)
    {
        return {};
    }
    auto transaction = sqlite_transaction::begin_immediate(journal);
    if (!transaction)
    {
        return std::move(transaction.error());
    }
    for (auto const* sql : {"DELETE FROM tasks WHERE user=?", "DELETE FROM text_outbox WHERE user=?", "DELETE FROM compose_drafts WHERE user=?"})
    {
        if (auto error = journal.exec(sql, user); error)
        {
            return error;
        }
    }
    return transaction->commit();
}
}
