#include "message_sync.hpp"

#include <utility>

namespace chat::detail
{
namespace
{
constexpr std::uint64_t kPageSize = 50;

messages_result with_messages(messages_result reply, messages_result stored)
{
    reply.messages = std::move(stored.messages);
    reply.has_more = stored.has_more;
    reply.has_newer = stored.has_newer;
    return reply;
}
}

void message_sync::request(request_params params, result_handler<messages_result> handler)
{
    host_.send_request("get_messages",
                       std::move(params),
                       [handler = std::move(handler)](auto response)
                       { handler(std::move(response).transform([](auto value) { return read_payload<messages_result>(value).value_or(messages_result{}); })); });
}

void message_sync::fetch(std::int64_t conversation, bool capture_unread, fetch_handler handler)
{
    auto const since = store_.span(conversation).revision;
    auto params = make_params("conversation", conversation, "since", since);
    if (capture_unread)
    {
        params.add("capture_unread", true);
    }
    host_.send_request("get_messages",
                       std::move(params),
                       [this, conversation, capture_unread, since, handler = std::move(handler)](auto response)
                       {
                           if (!response)
                           {
                               handler(std::unexpected(std::move(response.error())), false);
                               return;
                           }
                           messages_result page;
                           read_payload(*response, page);
                           auto const merged = store_.merge(conversation, since, *response, page);
                           if (merged == merge_result::kOutdated)
                           {
                               fetch(conversation, capture_unread, handler);
                               return;
                           }
                           if (merged == merge_result::kMerged)
                           {
                               caught_up_.insert(conversation);
                           }
                           handler(std::move(page), merged == merge_result::kMerged);
                       });
}

void message_sync::open(history_position position, result_handler<messages_result> handler)
{
    auto const conversation = position.conversation;
    auto const first_unread = position.unread ? store_.first_unread(conversation) : std::nullopt;
    auto const known = store_.span(conversation);
    auto const stored = known.revision > 0 && (position.message == 0 || known.reaches(position.message));
    if (stored)
    {
        auto page = store_.window(conversation, position.message ? position.message : first_unread.value_or(0));
        page.first_unread = first_unread;
        handler(std::move(page));
    }
    if (!online())
    {
        if (!stored)
        {
            handler(std::unexpected(make_error(error_kind::kTransport, "Not connected")));
        }
        return;
    }
    auto request_around = [this, conversation, handler](std::int64_t message, bool reset)
    {
        request(message ? make_params("conversation", conversation, "around", message) : make_params("conversation", conversation, "capture_unread", true),
                [handler, reset](std::expected<messages_result, error> page)
                {
                    if (page)
                    {
                        page->reset = reset;
                    }
                    handler(std::move(page));
                });
    };
    if ((position.message && !stored) || (position.unread && !first_unread && store_.unread(conversation) > kPageSize))
    {
        request_around(position.message, false);
        fetch(conversation, false, [](auto, bool) {});
        return;
    }
    fetch(conversation,
          position.unread,
          [this, position, request_around, handler](std::expected<messages_result, error> page, bool merged)
          {
              if (!page || !merged)
              {
                  handler(std::move(page));
                  return;
              }
              auto const anchor = position.message ? position.message : page->first_unread.value_or(0);
              if (anchor && !store_.span(position.conversation).reaches(anchor))
              {
                  request_around(position.message, page->reset);
                  return;
              }
              handler(with_messages(std::move(*page), store_.window(position.conversation, anchor)));
          });
}

void message_sync::refresh(std::int64_t conversation, std::int64_t after, result_handler<messages_result> handler)
{
    auto request_after = [this, conversation, after, handler] { request(make_params("conversation", conversation, "after", after), handler); };
    if (!store_.span(conversation).reaches(after + 1))
    {
        request_after();
        return;
    }
    fetch(conversation,
          false,
          [this, conversation, after, request_after, handler](std::expected<messages_result, error> page, bool merged)
          {
              if (!page)
              {
                  handler(std::move(page));
              }
              else if (!merged || !store_.span(conversation).reaches(after + 1))
              {
                  request_after();
              }
              else
              {
                  auto result = with_messages(std::move(*page), store_.after(conversation, after));
                  result.has_more = false;
                  handler(std::move(result));
              }
          });
}

void message_sync::older(std::int64_t conversation, std::int64_t before, result_handler<messages_result> handler)
{
    auto const known = store_.span(conversation);
    messages_result stored;
    if (known.reaches(before) && (!online() || caught_up_.contains(conversation)))
    {
        stored = store_.before(conversation, before);
    }
    else
    {
        stored.has_more = stored.local = true;
    }
    if (!stored.messages.empty() || !stored.has_more || !online())
    {
        handler(std::move(stored));
        return;
    }
    host_.send_request("get_messages",
                       make_params("conversation", conversation, "before", before),
                       [this, conversation, before, revision = known.revision, handler = std::move(handler)](auto response)
                       {
                           if (!response)
                           {
                               handler(std::unexpected(std::move(response.error())));
                               return;
                           }
                           if (store_.span(conversation).revision != revision)
                           {
                               older(conversation, before, handler);
                               return;
                           }
                           messages_result page;
                           read_payload(*response, page);
                           store_.prepend(conversation, before, *response, page);
                           handler(std::move(page));
                       });
}

void message_sync::refresh_next(std::vector<std::int64_t> conversations)
{
    if (conversations.empty() || !online())
    {
        return;
    }
    auto const next = conversations.back();
    conversations.pop_back();
    fetch(next, false, [this, conversations = std::move(conversations)](auto, bool) { refresh_next(conversations); });
}
}
