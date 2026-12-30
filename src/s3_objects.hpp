#ifndef CHAT_SRC_S3_OBJECTS_HPP
#define CHAT_SRC_S3_OBJECTS_HPP
#include <unordered_map>

#include "curl_transfers.hpp"
#include "s3_signer.hpp"
#include "upload_store.hpp"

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
    boost::capy::task<object_result<bool>> ensure_bucket(bool allow_create, std::string referenced_object);
    boost::capy::task<object_result<std::string>> initiate(multipart_upload const& task);
    boost::capy::task<object_result<void>> put_part(multipart_upload const& task, int number, std::string data);
    object_result<std::string> signed_url(std::string const& key, std::string const& multipart = {}, int part = 0) const;
    boost::capy::task<object_result<std::optional<std::pair<std::int64_t, std::string>>>> uploaded_part(multipart_upload const& task, int number);
    boost::capy::task<object_result<void>> complete(multipart_upload const& task);
    bool writing(std::string const& key) const { return active_writes_.contains(key); }
    boost::capy::task<object_result<void>> abort(std::string key, std::string multipart);
    boost::capy::task<object_result<void>> remove(std::string key);

   private:
    s3_settings settings_;
    std::unordered_map<std::string, std::size_t> active_writes_;
    curl_transfers transfers_{256};
};
#endif
