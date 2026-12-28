#ifndef CHAT_SRC_UPLOAD_STORE_HPP
#define CHAT_SRC_UPLOAD_STORE_HPP
#include <cstdint>
#include <expected>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

#include <chat/voice.hpp>

#include "conversation_store.hpp"
#include "sqlite_database.hpp"

struct upload_description
{
    std::int64_t conversation = 0, client_id = 0, size = -1;
    std::string filename, media_type, checksum;
    std::optional<chat::voice_info> voice;
};
struct attachment_part
{
    int number;
    std::int64_t offset, length;
    std::string etag;
};
struct multipart_upload : upload_description
{
    std::int64_t id, part_size;
    std::string key, multipart, state;
    std::vector<attachment_part> parts;
};
using upload_lookup = std::expected<std::optional<multipart_upload>, sqlite_error>;
upload_lookup read_upload(sqlite_database& db, std::int64_t user, std::string const& device, std::int64_t client_id);
upload_lookup begin_upload(sqlite_database& db, std::int64_t user, std::string const& device, upload_description const& input);
std::expected<bool, sqlite_error> register_uploaded_file(sqlite_database& db, std::int64_t upload);

std::expected<send_access, sqlite_error> active_upload(sqlite_database& db, multipart_upload const& upload, std::int64_t user);
std::expected<send_access, sqlite_error> commit_upload_part(
    sqlite_database& db, multipart_upload const& upload, std::int64_t user, attachment_part const& part, std::string_view etag);

enum class upload_halt
{
    kPause,
    kCancel
};
std::expected<bool, sqlite_error> halt_upload(sqlite_database& db, std::int64_t upload, upload_halt halt);
std::expected<bool, sqlite_error> touch_upload(sqlite_database& db, std::int64_t upload, bool resume);
std::expected<bool, sqlite_error> save_multipart_id(sqlite_database& db, std::int64_t upload, std::string_view multipart);
std::expected<bool, sqlite_error> pause_device_uploads(sqlite_database& db, std::int64_t user, std::string_view device);
std::expected<bool, sqlite_error> upload_discarding(sqlite_database& db, std::int64_t upload);
#endif
