#ifndef CHAT_CLIENT_SRC_ATTACHMENT_FILES_HPP
#define CHAT_CLIENT_SRC_ATTACHMENT_FILES_HPP
#include <chat/client.hpp>
#include "sqlite_database.hpp"
#include <stop_token>
#include <boost/capy/task.hpp>

class curl_transfers;

namespace chat::detail
{
struct inspected_file
{
    std::int64_t size, stamp;
    std::string checksum, media;
};
struct download_trace
{
    std::uint64_t id;
    std::int64_t conversation, message, item;
};
struct download_statistics
{
    std::int64_t bytes = 0;
    bool checksum_validated = false;
};
template <class T>
using file_result = std::expected<T, error>;
file_result<sqlite_database> open_transfer_journal(std::string const& directory, std::string const& endpoint);
file_result<std::string> installation_secret(sqlite_database& db);
std::string upload_filename(std::string const& path);
file_result<std::pair<std::int64_t, std::int64_t>> file_snapshot(std::string const& path);
file_result<inspected_file> inspect_file(std::string const& path, std::stop_token stop);
struct part_payload
{
    std::string bytes, md5;
};
file_result<part_payload> read_part(
    std::string const& path, inspected_file const& snapshot, std::int64_t offset, std::int64_t length, std::stop_token stop);
boost::capy::task<file_result<std::string>> put_part(curl_transfers& transfers,
                                                     std::string url,
                                                     std::string path,
                                                     inspected_file snapshot,
                                                     part_payload payload,
                                                     std::stop_token stop,
                                                     std::int64_t client_id,
                                                     int part);
boost::capy::task<file_result<std::string>> download_file(curl_transfers& transfers,
                                                          std::string url,
                                                          std::int64_t size,
                                                          std::string checksum,
                                                          std::string target,
                                                          std::stop_token stop,
                                                          download_options options,
                                                          download_trace trace,
                                                          download_statistics& statistics);
}
#endif
