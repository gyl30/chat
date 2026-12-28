#include "local_account.hpp"

#include <utility>

namespace chat::detail
{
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
