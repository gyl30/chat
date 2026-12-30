#include "local_copy.hpp"

#include <algorithm>
#include <chrono>
#include <iterator>
#include <utility>

namespace chat::detail
{
namespace
{
constexpr std::chrono::seconds kQuietSync{30};

void append(conversation_update& update, sync_page page)
{
    update.folders = std::move(page.folders);
    std::erase_if(update.conversations, [&page](auto const& entry) { return std::ranges::contains(page.removed, entry.id); });
    std::erase_if(update.removed, [&page](auto id) { return std::ranges::contains(page.conversations, id, &conversation::id); });
    std::ranges::move(page.conversations, std::back_inserter(update.conversations));
    std::ranges::move(page.removed, std::back_inserter(update.removed));
    std::ranges::move(page.people, std::back_inserter(update.people));
}
}

local_copy::local_copy(session_host& host)
    : host_(host), store_([this] { host_.report_error(local_storage_error("无法更新本机保存的会话和消息")); })
{
}

void local_copy::show(std::int64_t user)
{
    if (user == store_.user())
    {
        return;
    }
    store_.set_user(user);
    if (auto stored = store_.conversations(); !stored.conversations.empty())
    {
        host_.publish_conversations(std::move(stored));
    }
}

void local_copy::start()
{
    show(host_.remote_user());
    started_ = first_ = true;
    request_sync();
}

void local_copy::stop()
{
    started_ = again_ = scheduled_ = false;
    timer_.request_stop();
}

void local_copy::forget()
{
    stop();
    store_.set_user(0);
}

void local_copy::erase() { store_.erase(); }

void local_copy::request_sync()
{
    if (!started_)
    {
        return;
    }
    if (std::exchange(scheduled_, false))
    {
        timer_.request_stop();
    }
    if (in_flight_)
    {
        again_ = true;
        return;
    }
    in_flight_ = true;
    pending_ = {.user = store_.user()};
    auto cursor = store_.cursor();
    epoch_ = std::move(cursor.epoch);
    send(cursor.revision);
}

void local_copy::schedule_sync()
{
    if (!started_ || scheduled_)
    {
        return;
    }
    if (in_flight_)
    {
        again_ = true;
        return;
    }
    scheduled_ = true;
    timer_ = {};
    host_.run_after(kQuietSync,
                    timer_.get_token(),
                    [this]
                    {
                        scheduled_ = false;
                        request_sync();
                    });
}

void local_copy::send(std::int64_t since)
{
    pending_.complete |= since == 0;
    host_.send_request("sync",
                       make_params("since", since),
                       [this, since](auto response)
                       {
                           if (response)
                           {
                               receive(since, *response);
                               return;
                           }
                           finish();
                           if (response.error().kind != error_kind::kTransport)
                           {
                               host_.publish_conversations(std::unexpected(std::move(response.error())));
                           }
                       });
}

void local_copy::receive(std::int64_t since, dom::element reply)
{
    sync_page page;
    read_payload(reply, page);
    bool const replaced = since > 0 && page.epoch != epoch_;
    if (replaced || page.reset)
    {
        store_.erase();
        pending_ = {.user = store_.user(), .complete = true, .replaced = true};
    }
    epoch_ = page.epoch;
    if (replaced)
    {
        send(0);
        return;
    }
    store_.merge(reply, page);
    auto const next = page.more ? page.revision : 0;
    append(pending_, std::move(page));
    if (next)
    {
        send(next);
        return;
    }
    finish();
    if (std::exchange(first_, false))
    {
        messages_.refresh_outdated();
    }
}

void local_copy::finish()
{
    in_flight_ = false;
    if (pending_.folders)
    {
        host_.publish_conversations(std::exchange(pending_, {}));
    }
    if (std::exchange(again_, false))
    {
        request_sync();
    }
}

void local_copy::apply(list_change change)
{
    if (change.entry)
    {
        conversation_update update{.user = store_.user()};
        update.conversations.push_back(std::move(*change.entry));
        host_.publish_conversations(std::move(update));
        schedule_sync();
    }
    else if (change.incomplete)
    {
        request_sync();
    }
}

void local_copy::observe(std::string_view method, dom::element fields)
{
    auto number = [fields](std::string_view key) { return integer_field(fields, key).value_or(0); };
    if (method == "message" || method == "message_updated")
    {
        auto const value = read_payload<message>(fields).value_or(message{});
        store_.store(fields, value);
        if (method == "message")
        {
            apply(store_.receive(fields, value));
        }
    }
    else if (method == "reaction")
    {
        set_reactions(fields);
    }
    else if (method == "poll_updated")
    {
        set_poll(number("conversation"), number("message"), fields, false);
    }
    else if (method == "read")
    {
        set_read(number("conversation"), number("user"), number("message"));
    }
    else if (method == "conversation_view" && number("through") > 0)
    {
        clear_history(number("conversation"), number("through"));
    }
}

message local_copy::accept(dom::element response)
{
    auto value = read_receipt(response);
    store_.store(response, value);
    if (!value.edited_at && !value.deleted)
    {
        apply(store_.receive(response, value));
    }
    return value;
}

void local_copy::set_read(std::int64_t conversation, std::int64_t user, std::int64_t message)
{
    store_.set_read(conversation, user, message);
    if (user == store_.user())
    {
        apply(store_.read(conversation, message));
    }
}

void local_copy::set_reactions(dom::element update)
{
    auto number = [update](std::string_view key) { return integer_field(update, key).value_or(0); };
    if (auto const reactions = find_field(update, "reactions"))
    {
        store_.set_reactions(number("conversation"), number("message"), number("reaction_revision"), *reactions);
    }
}

void local_copy::set_poll(std::int64_t conversation, std::int64_t message, dom::element update, bool own)
{
    if (auto const summary = find_field(update, "summary"))
    {
        store_.set_poll(conversation, message, *summary, own);
    }
}
}
