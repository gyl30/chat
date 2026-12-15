#ifndef CHAT_COMMON_CURL_TRANSFERS_HPP
#define CHAT_COMMON_CURL_TRANSFERS_HPP

#include <condition_variable>
#include <cstddef>
#include <deque>
#include <expected>
#include <mutex>
#include <optional>
#include <thread>
#include <unordered_map>

#include <curl/curl.h>

#include <boost/capy/continuation.hpp>
#include <boost/capy/ex/io_env.hpp>
#include <boost/capy/task.hpp>

class curl_transfers
{
   public:
    enum class unavailable
    {
        kFull,
        kStopped,
    };

    explicit curl_transfers(std::size_t capacity);
    curl_transfers(curl_transfers const&) = delete;
    curl_transfers& operator=(curl_transfers const&) = delete;
    ~curl_transfers();
    void close();

    boost::capy::task<std::expected<CURLcode, unavailable>> run(CURL* easy);

   private:
    struct transfer
    {
        CURL* easy = nullptr;
        CURLcode code = CURLE_OK;
        boost::capy::continuation continuation;
        boost::capy::executor_ref executor;
    };
    struct operation;

    std::optional<unavailable> submit(transfer& item);
    void execute(std::stop_token stop);
    void finish(transfer& item, CURLcode code);

    std::size_t capacity_;
    CURLM* multi_ = nullptr;
    std::mutex mutex_;
    std::deque<transfer*> inbox_;
    std::size_t active_ = 0;
    bool stopping_ = false;
    std::unordered_map<CURL*, transfer*> running_;
    std::jthread thread_;
};

#endif
