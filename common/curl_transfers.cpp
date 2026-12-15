#include "curl_transfers.hpp"

#include <optional>
#include <utility>

struct curl_transfers::operation
{
    curl_transfers& owner;
    CURL* easy;
    transfer item;
    std::optional<std::expected<CURLcode, unavailable>> failure;

    bool await_ready() const noexcept { return false; }

    std::coroutine_handle<> await_suspend(std::coroutine_handle<> handle, boost::capy::io_env const* environment)
    {
        item.easy = easy;
        item.executor = environment->executor;
        item.continuation.h = handle;
        if (auto const error = owner.submit(item))
        {
            failure.emplace(std::unexpected(*error));
            return handle;
        }
        return std::noop_coroutine();
    }

    std::expected<CURLcode, unavailable> await_resume() { return failure ? *failure : std::expected<CURLcode, unavailable>(item.code); }
};

curl_transfers::curl_transfers(std::size_t capacity) : capacity_(capacity), multi_(curl_multi_init())
{
    thread_ = std::jthread([this](std::stop_token stop) { execute(stop); });
}

curl_transfers::~curl_transfers()
{
    close();
    curl_multi_cleanup(multi_);
}

void curl_transfers::close()
{
    {
        std::lock_guard lock(mutex_);
        stopping_ = true;
    }
    curl_multi_wakeup(multi_);
    if (thread_.joinable())
    {
        thread_.join();
    }
}

boost::capy::task<std::expected<CURLcode, curl_transfers::unavailable>> curl_transfers::run(CURL* easy)
{
    co_return co_await operation{*this, easy, {}, {}};
}

std::optional<curl_transfers::unavailable> curl_transfers::submit(transfer& item)
{
    {
        std::lock_guard lock(mutex_);
        if (stopping_)
        {
            return unavailable::kStopped;
        }
        if (active_ >= capacity_)
        {
            return unavailable::kFull;
        }
        ++active_;
        inbox_.push_back(&item);
    }
    curl_multi_wakeup(multi_);
    return std::nullopt;
}

void curl_transfers::finish(transfer& item, CURLcode code)
{
    curl_multi_remove_handle(multi_, item.easy);
    running_.erase(item.easy);
    item.code = code;
    {
        std::lock_guard lock(mutex_);
        --active_;
    }
    item.executor.post(item.continuation);
}

void curl_transfers::execute(std::stop_token)
{
    for (;;)
    {
        std::deque<transfer*> arrivals;
        bool stopping = false;
        {
            std::lock_guard lock(mutex_);
            arrivals.swap(inbox_);
            stopping = stopping_;
        }
        for (auto* item : arrivals)
        {
            if (stopping)
            {
                {
                    std::lock_guard lock(mutex_);
                    --active_;
                }
                item->code = CURLE_ABORTED_BY_CALLBACK;
                item->executor.post(item->continuation);
                continue;
            }
            running_.emplace(item->easy, item);
            curl_multi_add_handle(multi_, item->easy);
        }
        if (stopping)
        {
            while (!running_.empty())
            {
                finish(*running_.begin()->second, CURLE_ABORTED_BY_CALLBACK);
            }
            return;
        }
        int unfinished = 0;
        curl_multi_perform(multi_, &unfinished);
        int remaining = 0;
        while (auto* message = curl_multi_info_read(multi_, &remaining))
        {
            if (message->msg != CURLMSG_DONE)
            {
                continue;
            }
            if (auto const found = running_.find(message->easy_handle); found != running_.end())
            {
                finish(*found->second, message->data.result);
            }
        }
        curl_multi_poll(multi_, nullptr, 0, 1000, nullptr);
    }
}
