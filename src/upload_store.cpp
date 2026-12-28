#include "upload_store.hpp"
#include "timestamp.hpp"
#include "diagnostic_log.hpp"
#include "conversation_store.hpp"
#include "attachment_cleanup.hpp"
#include <chat/attachment.hpp>

upload_lookup read_upload(sqlite_database& db, std::int64_t user, std::string const& device, std::int64_t client_id)
{
    auto upload = query_row(
        db,
        "SELECT id,conversation,filename,media_type,size,checksum,object_key,multipart,part_size,state,duration_ms,lower(hex(waveform)) FROM "
        "attachment_uploads WHERE user_id=? AND "
        "device=? AND client_id=? AND touched>? AND state<>'discarding'",
        [client_id](sqlite_statement const& row)
        {
            multipart_upload t;
            t.id = row.column_int64(0);
            t.conversation = row.column_int64(1);
            t.filename = row.column_text(2);
            t.media_type = row.column_text(3);
            t.size = row.column_int64(4);
            t.checksum = row.column_text(5);
            t.key = row.column_text(6);
            t.multipart = row.column_text(7);
            t.part_size = row.column_int64(8);
            t.state = row.column_text(9);
            if (!row.column_is_null(10))
            {
                t.voice = chat::voice_info{row.column_int64(10), std::string(row.column_text(11))};
            }
            t.client_id = client_id;
            return t;
        },
        user,
        device,
        client_id,
        epoch_milliseconds() - chat::kUploadRetentionSeconds * 1000);
    if (!upload || !*upload)
    {
        return upload;
    }
    auto& t = **upload;
    auto parts = for_each_row(
        db,
        "SELECT number,offset,length,etag FROM attachment_parts WHERE upload=? ORDER BY number",
        [&t](sqlite_statement const& row)
        { t.parts.emplace_back(static_cast<int>(row.column_int64(0)), row.column_int64(1), row.column_int64(2), std::string(row.column_text(3))); },
        t.id);
    if (!parts)
    {
        return std::unexpected(parts.error());
    }
    return upload;
}

upload_lookup begin_upload(sqlite_database& db, std::int64_t user, std::string const& device, upload_description const& input)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto allowed = can_send_to_conversation(db, input.conversation, user);
    if (!allowed)
    {
        return std::unexpected(allowed.error());
    }
    if (*allowed != send_access::kAllowed)
    {
        return std::nullopt;
    }
    auto now = epoch_milliseconds();
    if (auto e = db.exec(R"SQL(
            INSERT INTO attachment_uploads(user_id,device,client_id,conversation,filename,media_type,size,checksum,part_size,state,created_at,touched,
                                           duration_ms,waveform)
            SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,'active',?10,?10,?11,CASE WHEN ?11 IS NULL THEN NULL ELSE unhex(?12) END
            WHERE NOT EXISTS(SELECT 1 FROM files WHERE uploader_id=?1 AND upload_client_id=?3)
            ON CONFLICT(user_id,client_id) DO NOTHING
        )SQL",
                         user,
                         device,
                         input.client_id,
                         input.conversation,
                         input.filename,
                         input.media_type,
                         input.size,
                         input.checksum,
                         chat::kAttachmentPartSize,
                         now,
                         input.voice ? std::optional(input.voice->duration_ms) : std::nullopt,
                         input.voice ? std::string_view(input.voice->waveform) : std::string_view{});
        e)
    {
        return std::unexpected(e);
    }
    bool const created = db.changes() == 1;
    if (created)
    {
        auto id = db.last_insert_rowid();
        if (auto e = db.exec(R"SQL(WITH RECURSIVE parts(n,off) AS (VALUES(1,0) UNION ALL SELECT n+1,off+?2 FROM parts WHERE off+?2<?3)
          INSERT INTO attachment_parts(upload,number,offset,length) SELECT ?1,n,off,min(?2,?3-off) FROM parts)SQL",
                             id,
                             chat::kAttachmentPartSize,
                             input.size);
            e)
        {
            return std::unexpected(e);
        }
    }
    auto t = read_upload(db, user, device, input.client_id);
    if (!t || !*t)
    {
        return t;
    }
    if (created)
    {
        if (auto reserved = reserve_attachment_object(db, (*t)->key, now); !reserved)
        {
            return std::unexpected(reserved.error());
        }
    }
    if ((*t)->size != input.size || (*t)->checksum != input.checksum || (*t)->conversation != input.conversation ||
        (*t)->filename != input.filename || (*t)->media_type != input.media_type || (*t)->voice != input.voice)
    {
        return std::nullopt;
    }
    if (auto e = db.exec("UPDATE attachment_uploads SET state='active',touched=? WHERE id=?", now, (*t)->id); e)
    {
        return std::unexpected(e);
    }
    if (auto e = tx->commit(); e)
    {
        return std::unexpected(e);
    }
    (*t)->state = "active";
    return t;
}

std::expected<bool, sqlite_error> register_uploaded_file(sqlite_database& db, std::int64_t upload)
{
    auto now = epoch_milliseconds();
    if (auto e =
            db.exec(R"SQL(INSERT INTO files(object_key,uploader_id,upload_client_id,filename,media_type,size,checksum,created_at,duration_ms,waveform)
        SELECT u.object_key,u.user_id,u.client_id,u.filename,u.media_type,u.size,u.checksum,?2,u.duration_ms,u.waveform FROM attachment_uploads u
        JOIN attachment_cleanup c ON c.object_key=u.object_key AND c.reserved_at>0 WHERE u.id=?1 AND u.state='active')SQL",
                    upload,
                    now);
        e)
    {
        return std::unexpected(e);
    }
    if (!db.changes())
    {
        return false;
    }
    if (auto e = db.exec("DELETE FROM attachment_uploads WHERE id=?", upload); e)
    {
        return std::unexpected(e);
    }
    return true;
}

std::expected<send_access, sqlite_error> active_upload(sqlite_database& db, multipart_upload const& upload, std::int64_t user)
{
    auto found = row_exists(db, "SELECT 1 FROM attachment_uploads WHERE id=? AND state='active' AND multipart=?", upload.id, upload.multipart);
    if (!found)
    {
        return std::unexpected(found.error());
    }
    return *found ? can_send_to_conversation(db, upload.conversation, user) : std::expected<send_access, sqlite_error>(send_access::kUnavailable);
}

std::expected<send_access, sqlite_error> commit_upload_part(
    sqlite_database& db, multipart_upload const& upload, std::int64_t user, attachment_part const& part, std::string_view etag)
{
    auto tx = sqlite_transaction::begin_immediate(db);
    if (!tx)
    {
        return std::unexpected(tx.error());
    }
    auto access = active_upload(db, upload, user);
    if (!access || *access != send_access::kAllowed)
    {
        return access;
    }
    auto written = exec_changed(db,
                                "UPDATE attachment_parts SET etag=?,confirmed_at=COALESCE(confirmed_at,?) "
                                "WHERE upload=? AND number=? AND (etag IS NULL OR etag=?)",
                                etag,
                                epoch_milliseconds(),
                                upload.id,
                                part.number,
                                etag);
    if (!written)
    {
        return std::unexpected(written.error());
    }
    if (!*written)
    {
        return send_access::kUnavailable;
    }
    if (auto error = tx->commit(); error)
    {
        return std::unexpected(error);
    }
    chat::diagnostics::log("layer=server event=part_commit user={} client_id={} upload={} part={} bytes={}",
                           user,
                           upload.client_id,
                           upload.id,
                           part.number,
                           part.length);
    return send_access::kAllowed;
}

std::expected<bool, sqlite_error> halt_upload(sqlite_database& db, std::int64_t upload, upload_halt halt)
{
    return exec_changed(db,
                        "UPDATE attachment_uploads SET state=?,touched=? WHERE id=? AND state<>'discarding'",
                        halt == upload_halt::kCancel ? "discarding" : "paused",
                        epoch_milliseconds(),
                        upload);
}

std::expected<bool, sqlite_error> touch_upload(sqlite_database& db, std::int64_t upload, bool resume)
{
    return exec_changed(db,
                        resume ? "UPDATE attachment_uploads SET touched=?,state='active' WHERE id=? AND state IN ('active','paused')"
                               : "UPDATE attachment_uploads SET touched=? WHERE id=? AND state='active'",
                        epoch_milliseconds(),
                        upload);
}

std::expected<bool, sqlite_error> save_multipart_id(sqlite_database& db, std::int64_t upload, std::string_view multipart)
{
    return exec_changed(db, "UPDATE attachment_uploads SET multipart=? WHERE id=? AND multipart='' AND state='active'", multipart, upload);
}

std::expected<bool, sqlite_error> upload_discarding(sqlite_database& db, std::int64_t upload)
{
    return row_exists(db, "SELECT 1 FROM attachment_uploads WHERE id=? AND state<>'discarding'", upload)
        .transform([](bool active) { return !active; });
}

std::expected<bool, sqlite_error> pause_device_uploads(sqlite_database& db, std::int64_t user, std::string_view device)
{
    return exec_changed(db,
                        "UPDATE attachment_uploads SET state='paused',touched=? WHERE user_id=? AND device=? AND state='active'",
                        epoch_milliseconds(),
                        user,
                        device);
}
