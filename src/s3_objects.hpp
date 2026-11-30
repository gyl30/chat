#ifndef CHAT_SRC_S3_OBJECTS_HPP
#define CHAT_SRC_S3_OBJECTS_HPP
#include <unordered_map>

#include "blocking_worker.hpp"
#include "upload_store.hpp"

struct s3_settings
{
    std::string endpoint, bucket, access_key, secret_key, region, presign_endpoint;
    bool https = true;
};
struct s3_error
{
    int status;
    std::string_view reason;
};
template <typename T>
using object_result = std::expected<T, s3_error>;

class s3_objects
{
   public:
    explicit s3_objects(s3_settings settings);
    // Blocking startup check, before the server starts its executor.
    object_result<bool> ensure_bucket(bool allow_create, std::string const& referenced_object);
    boost::capy::task<object_result<std::string>> initiate(multipart_upload const& task);
    object_result<std::string> signed_url(std::string const& key, std::string const& multipart = {}, int part = 0) const;
    boost::capy::task<object_result<std::optional<std::pair<std::int64_t, std::string>>>> uploaded_part(multipart_upload const& task, int number);
    boost::capy::task<object_result<void>> complete(multipart_upload const& task);
    bool writing(std::string const& key) const { return active_writes_.contains(key); }
    boost::capy::task<object_result<void>> abort(std::string key, std::string multipart);
    boost::capy::task<object_result<void>> remove(std::string key);

   private:
    s3_settings settings_;
    // Accessed on the service executor, never by a blocking worker.
    std::unordered_map<std::string, std::size_t> active_writes_;
    // Concurrent client bursts should queue instead of rejecting after only a few file operations.
    // Keep both the backlog and the number of concurrent calls to storage bounded.
    blocking_worker worker_{32, 2};
};
#endif
