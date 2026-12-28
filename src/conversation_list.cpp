#include "conversation_store.hpp"
#include "server_sql.hpp"

#include <limits>
#include <utility>

std::expected<std::string, sqlite_error> read_conversation_list(sqlite_database& db,
                                                                std::int64_t user,
                                                                std::optional<chat::conversation_cursor> before,
                                                                bool include_hidden)
{
    constexpr auto kMax = std::numeric_limits<std::int64_t>::max();
    return query_row(
               db,
               kConversationList,
               [](sqlite_statement const& row) { return std::string(row.column_text(0)); },
               user,
               before ? static_cast<int>(before->pinned) : 2,
               before ? before->activity : kMax,
               before ? before->id : kMax,
               static_cast<int>(include_hidden))
        .transform([](auto json) { return std::move(json).value_or(std::string{}); });
}
