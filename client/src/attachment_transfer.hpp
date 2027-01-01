#ifndef CHAT_CLIENT_SRC_ATTACHMENT_TRANSFER_HPP
#define CHAT_CLIENT_SRC_ATTACHMENT_TRANSFER_HPP

#include <cstdint>
#include <deque>
#include <expected>
#include <functional>
#include <memory>
#include <optional>
#include <stop_token>
#include <string>
#include <unordered_map>
#include <vector>

#include <boost/capy/task.hpp>

#include <chat/client.hpp>

#include "attachment_files.hpp"
#include "blocking_worker.hpp"
#include "curl_transfers.hpp"
#include "session_host.hpp"
#include "transfer_slots.hpp"

namespace chat::detail
{
class attachment_transfer
{
   public:
    explicit attachment_transfer(session_host& host) : host_(host) {}

    boost::capy::task<> upload(pending_attachment task, result_handler<message> handler, std::function<void(std::int64_t, std::int64_t)> progress);
    boost::capy::task<> restore(result_handler<std::vector<pending_attachment>> handler);
    boost::capy::task<> interrupt(std::int64_t id, bool cancel, result_handler<bool> handler);
    boost::capy::task<> download(std::int64_t conversation,
                                 std::int64_t message,
                                 std::int64_t item,
                                 std::string target,
                                 download_options options,
                                 result_handler<std::string> handler);

    void reopen() { transfer_stop_ = std::stop_source{}; }
    void stop();
    void close() { transfers_.close(); }
    bool retire_published_attachment(message const& receipt, std::optional<std::int64_t> size = std::nullopt);

   private:
    enum class upload_phase
    {
        kPreparing,
        kPutting,
        kWaiting,
        kPublishing,
    };
    struct upload_job
    {
        pending_attachment task;
        inspected_file file;
        std::stop_source stop;
        upload_phase phase = upload_phase::kPreparing;
        result_handler<message> handler;
        std::function<void(std::int64_t, std::int64_t)> progress;
    };
    using job_ptr = std::shared_ptr<upload_job>;
    struct upload_record
    {
        std::string checksum;
        bool resuming;
    };

    sqlite_database& journal() { return host_.database(); }
    void publish_ready(std::int64_t conversation);
    void end_upload(job_ptr const& job, std::expected<message, error> result);
    void accept_file_message(job_ptr const& job, simdjson::dom::element const& response);
    boost::capy::task<> transfer_part(job_ptr job, std::string url, int number, std::int64_t offset, std::int64_t length);
    void on_grant(job_ptr const& job, std::expected<simdjson::dom::element, error> response);
    std::expected<upload_record, char const*> prepare_upload_record(pending_attachment const& task, std::int64_t size, std::int64_t stamp);
    boost::capy::task<> save_download(download_trace trace,
                                      std::string url,
                                      std::string checksum,
                                      std::int64_t size,
                                      std::string target,
                                      result_handler<std::string> handler,
                                      std::stop_token stop,
                                      download_options options);

    session_host& host_;
    blocking_worker file_worker_{64, 2};
    std::stop_source transfer_stop_;
    curl_transfers transfers_{64};
    transfer_slots slots_{2};
    std::unordered_map<std::int64_t, job_ptr> uploads_;
    std::unordered_map<std::int64_t, std::deque<job_ptr>> publish_order_;
};
}

#endif
