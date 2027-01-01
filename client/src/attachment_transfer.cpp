#include "attachment_transfer.hpp"

#include <atomic>
#include <filesystem>

#include "diagnostic_log.hpp"

namespace chat::detail
{
namespace
{
static error file_queue_error(blocking_worker::unavailable) { return make_error(error_kind::kFileTransfer, "附件工作线程繁忙，请稍后继续"); }

void complete_download(download_trace trace,
                       result_handler<std::string> const& handler,
                       file_result<std::string> result,
                       download_statistics statistics = {})
{
    diagnostics::log(
        "layer=sdk event=download_end transfer={} conversation={} message_id={} item={} bytes={} ok={} checksum_validated={} error_kind={} code={}",
        trace.id,
        trace.conversation,
        trace.message,
        trace.item,
        statistics.bytes,
        bool(result),
        statistics.checksum_validated,
        result ? -1 : static_cast<int>(result.error().kind),
        result ? 0 : result.error().code);
    if (handler)
    {
        handler(std::move(result));
    }
}
}

bool attachment_transfer::retire_published_attachment(message const& receipt, std::optional<std::int64_t> size)
{
    if (!size && receipt.attachment)
    {
        size = receipt.attachment->size;
    }
    if (host_.remote_user() == 0 || receipt.from != host_.remote_user() || !receipt.client_id || !size || !journal().is_open())
    {
        return false;
    }

    if (auto e = journal().exec("DELETE FROM tasks WHERE user=? AND client=? AND conversation=? AND size=?",
                                host_.remote_user(),
                                *receipt.client_id,
                                receipt.conversation,
                                *size);
        e)
    {
        diagnostics::log("layer=sdk event=attachment_task_removal_failed user={} client_id={} message_id={} code={}",
                         host_.remote_user(),
                         *receipt.client_id,
                         receipt.id,
                         e.code);
        host_.report_error(make_error(error_kind::kFileTransfer, "无法清理已发送的本地上传记录"));
        return false;
    }
    else if (journal().changes() != 0)
    {
        diagnostics::log(
            "layer=sdk event=attachment_task_removed user={} client_id={} message_id={}", host_.remote_user(), *receipt.client_id, receipt.id);
    }
    return true;
}

void attachment_transfer::end_upload(job_ptr const& job, std::expected<message, error> result)
{
    auto it = uploads_.find(job->task.client_id);
    if (it == uploads_.end() || it->second != job)
    {
        return;
    }
    uploads_.erase(it);
    auto const room = publish_order_.find(job->task.conversation);
    auto& order = room->second;
    if (order.front() == job)
    {
        order.pop_front();
    }
    else
    {
        std::erase(order, job);
    }
    if (order.empty())
    {
        publish_order_.erase(room);
    }
    if (host_.shutting_down())
    {
        return;
    }
    if (result)
    {
        retire_published_attachment(*result, job->file.size);
    }
    else if (!job->stop.stop_requested() && host_.can_send())
    {
        host_.send_request("pause_attachment", make_params("upload", job->task.client_id), [](auto) {});
    }
    job->handler(std::move(result));
    publish_ready(job->task.conversation);
}
void attachment_transfer::accept_file_message(job_ptr const& job, dom::element const& response) { end_upload(job, host_.accept_message(response)); }
boost::capy::task<> attachment_transfer::transfer_part(job_ptr job, std::string url, int number, std::int64_t offset, std::int64_t length)
{
    if (job->stop.stop_requested())
    {
        co_return;
    }
    job->phase = upload_phase::kPutting;
    auto const client_id = job->task.client_id;
    auto payload =
        co_await file_worker_.run([&] { return read_part(job->task.path, job->file, offset, length, job->stop.get_token()); }, file_queue_error);
    file_result<std::string> result = std::unexpected(payload ? error{} : payload.error());
    if (payload)
    {
        auto const slot = co_await slots_.acquire();
        result =
            co_await put_part(transfers_, std::move(url), job->task.path, job->file, std::move(*payload), job->stop.get_token(), client_id, number);
    }
    job->phase = upload_phase::kPreparing;
    diagnostics::log(
        "layer=sdk event=part_put client_id={} upload={} part={} part_size={} ok={}", client_id, client_id, number, length, bool(result));
    if (job->stop.stop_requested() || host_.shutting_down())
    {
        end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "上传已暂停")));
        co_return;
    }
    if (!result)
    {
        end_upload(job, std::unexpected(result.error()));
        co_return;
    }
    host_.send_request("confirm_attachment",
                       make_params("upload", job->task.client_id, "number", number, "etag", *result),
                       [this, job](auto r) { on_grant(job, std::move(r)); });
}
void attachment_transfer::on_grant(job_ptr const& job, std::expected<dom::element, error> response)
{
    if (job->stop.stop_requested() || host_.shutting_down())
    {
        return;
    }
    if (!response)
    {
        end_upload(job, std::unexpected(response.error()));
        return;
    }
    if (auto msg = find_field(*response, "message"))
    {
        accept_file_message(job, *msg);
        return;
    }
    struct part_grant
    {
        std::int64_t number = 0, offset = 0, length = 0, part_size = 0, part_count = 0;
        std::string url;
    };
    part_grant grant;
    read_payload(*response, grant);
    auto const n = grant.number, offset = grant.offset, length = grant.length, part_size = grant.part_size, count = grant.part_count;
    if (journal().exec("UPDATE tasks SET touched=CAST(strftime('%s','now') AS INTEGER),part_size=?,count=?,number=?,confirmed=?,length=? WHERE "
                       "user=? AND client=?",
                       part_size,
                       count,
                       n,
                       offset,
                       length,
                       host_.remote_user(),
                       job->task.client_id))
    {
        end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "无法保存分片进度")));
        return;
    }
    if (job->progress)
    {
        job->progress(offset, job->file.size);
    }
    diagnostics::log("layer=sdk event=part_progress user={} client_id={} next_part={} confirmed={} size={}",
                     host_.remote_user(),
                     job->task.client_id,
                     n,
                     offset,
                     job->file.size);
    if (n)
    {
        host_.spawn(transfer_part(job, std::move(grant.url), static_cast<int>(n), offset, length));
        return;
    }
    job->phase = upload_phase::kWaiting;
    publish_ready(job->task.conversation);
}

void attachment_transfer::publish_ready(std::int64_t conversation)
{
    auto const room = publish_order_.find(conversation);
    if (room == publish_order_.end() || transfer_stop_.stop_requested())
    {
        return;
    }
    auto job = room->second.front();
    if (job->phase != upload_phase::kWaiting)
    {
        return;
    }
    job->phase = upload_phase::kPublishing;
    request_params params = make_params("upload", job->task.client_id);
    if (job->task.reply_to)
    {
        params.add("reply_to", job->task.reply_to);
    }
    if (!job->task.caption.empty())
    {
        params.add("caption", job->task.caption);
    }
    host_.send_request("finish_attachment",
                       std::move(params),
                       [this, job](auto r)
                       {
                           if (job->stop.stop_requested())
                           {
                               return;
                           }
                           if (!r)
                           {
                               end_upload(job, std::unexpected(r.error()));
                               return;
                           }
                           accept_file_message(job, *r);
                       });
}
std::expected<attachment_transfer::upload_record, char const*> attachment_transfer::prepare_upload_record(pending_attachment const& task,
                                                                                                          std::int64_t size,
                                                                                                          std::int64_t stamp)
{
    if (journal().exec("INSERT OR IGNORE INTO tasks(user,client,conversation,path,size,stamp,reply,caption,voice_duration,voice_waveform,checksum) "
                       "VALUES(?,?,?,?,?,?,?,?,?,?,'')",
                       host_.remote_user(),
                       task.client_id,
                       task.conversation,
                       task.path,
                       size,
                       stamp,
                       task.reply_to,
                       task.caption,
                       task.voice ? std::optional(task.voice->duration_ms) : std::nullopt,
                       task.voice ? std::string_view(task.voice->waveform) : std::string_view{}))
    {
        return std::unexpected("无法保存上传任务");
    }
    auto stored = query_row(
        journal(),
        "SELECT path,conversation,size,stamp,checksum,part_size FROM tasks WHERE user=? AND client=?",
        [&](sqlite_statement const& row)
        {
            auto const unchanged = row.column_text(0) == task.path && row.column_int64(1) == task.conversation && row.column_int64(2) == size &&
                                   row.column_int64(3) == stamp;
            return std::pair{unchanged, upload_record{std::string(row.column_text(4)), row.column_int64(5) > 0}};
        },
        host_.remote_user(),
        task.client_id);
    if (!stored)
    {
        return std::unexpected("无法读取上传记录");
    }
    if (!*stored)
    {
        return std::unexpected("上传记录不可用");
    }
    if (!(*stored)->first)
    {
        return std::unexpected("原文件已变更，无法继续上传");
    }
    return std::move((*stored)->second);
}

boost::capy::task<> attachment_transfer::upload(pending_attachment task,
                                                result_handler<message> handler,
                                                std::function<void(std::int64_t, std::int64_t)> progress)
{
    if (!journal().is_open())
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
        co_return;
    }
    if (!host_.remote_user() || uploads_.contains(task.client_id))
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "尚未登录或任务正在上传")));
        co_return;
    }
    std::error_code path_error;
    auto absolute = std::filesystem::absolute(task.path, path_error);
    if (path_error)
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法定位原文件")));
        co_return;
    }
    task.path = absolute.string();
    auto job = std::make_shared<upload_job>();
    job->task = std::move(task);
    job->handler = std::move(handler);
    job->progress = std::move(progress);
    auto const& t = job->task;
    uploads_.emplace(t.client_id, job);
    publish_order_[t.conversation].push_back(job);
    auto fail = [&](std::string msg) { end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, std::move(msg)))); };
    auto fp = file_snapshot(t.path);
    if (!fp)
    {
        fail(fp.error().message);
        co_return;
    }
    auto saved = prepare_upload_record(t, fp->first, fp->second);
    if (!saved)
    {
        fail(saved.error());
        co_return;
    }
    auto file = co_await file_worker_.run([&] { return inspect_file(t.path, job->stop.get_token()); }, file_queue_error);
    if (job->stop.stop_requested() || host_.shutting_down())
    {
        co_return;
    }
    if (!file)
    {
        end_upload(job, std::unexpected(file.error()));
        co_return;
    }
    if (file->size != fp->first || file->stamp != fp->second || (!saved->checksum.empty() && file->checksum != saved->checksum))
    {
        fail("原文件已变更，无法继续上传");
        co_return;
    }
    job->file = std::move(*file);
    if (journal().exec("UPDATE tasks SET checksum=?,reply=?,caption=? WHERE user=? AND client=?",
                       job->file.checksum,
                       t.reply_to,
                       t.caption,
                       host_.remote_user(),
                       t.client_id))
    {
        fail("无法保存文件校验信息");
        co_return;
    }
    if (saved->resuming)
    {
        diagnostics::log("layer=sdk event=attachment_resume user={} conversation={} client_id={}", host_.remote_user(), t.conversation, t.client_id);
        host_.send_request("resume_attachment", make_params("upload", t.client_id), [this, job](auto r) { on_grant(job, std::move(r)); });
        co_return;
    }
    diagnostics::log("layer=sdk event=attachment_begin user={} conversation={} client_id={} bytes={} sha256={}",
                     host_.remote_user(),
                     t.conversation,
                     t.client_id,
                     job->file.size,
                     job->file.checksum);
    auto params = make_params("conversation",
                              t.conversation,
                              "client_id",
                              t.client_id,
                              "size",
                              job->file.size,
                              "filename",
                              t.filename,
                              "media_type",
                              t.voice ? std::string(kVoiceMediaType) : job->file.media,
                              "checksum",
                              job->file.checksum);
    if (t.voice)
    {
        params.add("voice", *t.voice);
    }
    host_.send_request("begin_attachment", std::move(params), [this, job](auto r) { on_grant(job, std::move(r)); });
}
boost::capy::task<> attachment_transfer::restore(result_handler<std::vector<pending_attachment>> handler)
{
    std::vector<pending_attachment> records;
    std::vector<std::size_t> awaiting_receipts;
    if (!host_.remote_user())
    {
        handler(std::unexpected(make_error(error_kind::kTransport, "Not authenticated")));
        co_return;
    }
    if (!journal().is_open())
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
        co_return;
    }
    auto loaded = for_each_row(
        journal(),
        "SELECT client,conversation,path,size,reply,confirmed,part_size>0 AND number=0 AND confirmed=size,caption,voice_duration,voice_waveform "
        "FROM tasks WHERE user=? ORDER BY client",
        [&](sqlite_statement const& row)
        {
            auto path = std::string(row.column_text(2));
            auto name = upload_filename(path);
            if (row.column_int64(6))
            {
                awaiting_receipts.push_back(records.size());
            }
            records.push_back(
                {row.column_int64(0),
                 row.column_int64(1),
                 row.column_int64(3),
                 row.column_int64(4),
                 row.column_int64(5),
                 std::move(path),
                 std::move(name),
                 std::string(row.column_text(7)),
                 row.column_is_null(8) ? std::nullopt : std::optional(voice_info{row.column_int64(8), std::string(row.column_text(9))})});
        },
        host_.remote_user());
    if (!loaded)
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法读取上传任务")));
        co_return;
    }
    if (awaiting_receipts.empty())
    {
        handler(std::move(records));
        co_return;
    }

    struct restore_result
    {
        std::vector<pending_attachment> records;
        std::size_t outstanding;
        result_handler<std::vector<pending_attachment>> handler;
    };
    auto restored = std::make_shared<restore_result>(restore_result{std::move(records), awaiting_receipts.size(), std::move(handler)});
    auto const user = host_.remote_user();
    for (auto const index : awaiting_receipts)
    {
        host_.send_request("query_attachment",
                           make_params("upload", restored->records[index].client_id),
                           [this, restored, index, user](auto response)
                           {
                               auto& task = restored->records[index];
                               auto wrapped = response && host_.remote_user() == user ? find_field(*response, "message") : std::nullopt;
                               if (wrapped && !wrapped->is_null() && retire_published_attachment(read_receipt(*wrapped), task.size))
                               {
                                   task.client_id = 0;
                               }
                               if (--restored->outstanding == 0)
                               {
                                   std::erase_if(restored->records, [](auto const& item) { return item.client_id == 0; });
                                   restored->handler(std::move(restored->records));
                               }
                           });
    }
    co_return;
}
boost::capy::task<> attachment_transfer::interrupt(std::int64_t id, bool cancel, result_handler<bool> handler)
{
    if (!journal().is_open())
    {
        handler(std::unexpected(make_error(error_kind::kFileTransfer, "本地上传目录不可用，请检查应用数据目录权限")));
        co_return;
    }
    if (auto it = uploads_.find(id); it != uploads_.end())
    {
        auto job = it->second;
        job->stop.request_stop();
        if (job->phase != upload_phase::kPutting)
        {
            end_upload(job, std::unexpected(make_error(error_kind::kFileTransfer, "上传已暂停")));
        }
    }
    host_.send_request(
        cancel ? "cancel_attachment" : "pause_attachment",
        make_params("upload", id),
        [this, id, cancel, handler = std::move(handler)](auto r)
        {
            if (!r && !r.error().is(rpc_error::kUploadUnavailable))
            {
                handler(std::unexpected(r.error()));
                return;
            }
            if (cancel && journal().exec("DELETE FROM tasks WHERE user=? AND client=?", host_.remote_user(), id))
            {
                handler(std::unexpected(make_error(error_kind::kFileTransfer, "无法清理上传记录")));
                return;
            }
            diagnostics::log(
                "layer=sdk event={} user={} client_id={}", cancel ? "attachment_cancelled" : "attachment_paused", host_.remote_user(), id);
            handler(true);
        });
    co_return;
}
boost::capy::task<> attachment_transfer::save_download(download_trace trace,
                                                       std::string url,
                                                       std::string checksum,
                                                       std::int64_t size,
                                                       std::string target,
                                                       result_handler<std::string> handler,
                                                       std::stop_token stop,
                                                       download_options options)
{
    download_statistics statistics;
    auto const slot = co_await slots_.acquire();
    auto result =
        co_await download_file(transfers_, std::move(url), size, std::move(checksum), std::move(target), stop, std::move(options), trace, statistics);
    complete_download(trace, host_.shutting_down() ? result_handler<std::string>{} : std::move(handler), std::move(result), statistics);
}
boost::capy::task<> attachment_transfer::download(std::int64_t conversation,
                                                  std::int64_t message,
                                                  std::int64_t item,
                                                  std::string target,
                                                  download_options options,
                                                  result_handler<std::string> handler)
{
    static std::atomic_uint64_t next_transfer_id{};
    download_trace const trace{diagnostics::enabled() ? ++next_transfer_id : 0, conversation, message, item};
    auto params = make_params("conversation", conversation, "message", message);
    if (item)
    {
        params.add("item", item);
    }
    diagnostics::log("layer=sdk event=download_start transfer={} conversation={} message_id={} item={} connection={} request_id={}",
                     trace.id,
                     conversation,
                     message,
                     item,
                     host_.connection_serial(),
                     host_.pending_request_id());
    host_.send_request(
        "get_attachment",
        std::move(params),
        [this, trace, target = std::move(target), handler = std::move(handler), options = std::move(options), stop = transfer_stop_.get_token()](
            auto r) mutable
        {
            if (stop.stop_requested() || (options.control && options.control->cancelled()))
            {
                complete_download(trace, handler, std::unexpected(make_error(error_kind::kFileTransfer, "下载已取消或连接已断开")));
                return;
            }
            if (!r)
            {
                complete_download(trace, handler, std::unexpected(r.error()));
                return;
            }
            struct download_grant
            {
                std::int64_t size = 0;
                std::string url, checksum;
            };
            download_grant grant;
            read_payload(*r, grant);
            if (grant.size > options.limit)
            {
                complete_download(trace, handler, std::unexpected(make_error(error_kind::kFileTransfer, "附件过大")));
                return;
            }
            host_.spawn(save_download(trace,
                                      std::move(grant.url),
                                      std::move(grant.checksum),
                                      grant.size,
                                      std::move(target),
                                      std::move(handler),
                                      std::move(stop),
                                      std::move(options)));
        });
    co_return;
}
void attachment_transfer::stop()
{
    transfer_stop_.request_stop();
    auto const jobs = uploads_;
    for (auto const& [id, job] : jobs)
    {
        job->stop.request_stop();
        if (job->phase != upload_phase::kPutting)
        {
            end_upload(job, std::unexpected(make_error(error_kind::kTransport, "连接已断开，上传已暂停")));
        }
    }
}
}
