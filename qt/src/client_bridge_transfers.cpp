#include "client_bridge.hpp"
#include "sdk_conversion.hpp"
#include "clipboard_image.hpp"

#include <optional>
#include <utility>

#include <QFile>
#include <QMetaObject>
#include <QTemporaryDir>

void client_bridge::send_attachment(qint64 conversation, QString path, qint64 reply_to, qint64 client_id)
{
    auto progress = [this, client_id, g = connection_generation_.load()](auto bytes, auto total)
    { post_result(g, [this, client_id, bytes, total] { emit attachment_progress(client_id, bytes, total); }); };
    client_->send_attachment(
        {
            .conversation = conversation,
            .path = path.toStdString(),
            .reply_to = reply_to,
            .client_id = client_id,
            .progress = std::move(progress),
        },
        send_result(conversation, client_id, path));
}
void client_bridge::restore_attachments()
{
    client_->get_pending_attachments(deliver(
        [this](auto result)
        {
            if (!result)
            {
                emit error(display_error(result.error()));
                return;
            }
            for (auto const& t : *result)
            {
                emit attachment_restored(t.conversation, t.client_id, QString::fromStdString(t.path), t.size, t.reply_to, t.confirmed);
            }
        }));
}
void client_bridge::interrupt_attachment(qint64 id, bool cancel, QString path)
{
    client_->interrupt_attachment(id,
                                  cancel,
                                  [this, id, cancel, path = std::move(path), g = connection_generation_.load()](auto result)
                                  {
                                      if (result && cancel)
                                      {
                                          remove_clipboard_image(path, id);
                                      }
                                      post_result(g,
                                                  [this, id, cancel, result = std::move(result)]
                                                  {
                                                      if (!result)
                                                      {
                                                          emit error(display_error(result.error()));
                                                          return;
                                                      }
                                                      if (cancel)
                                                      {
                                                          emit attachment_cancelled(id);
                                                      }
                                                  });
                                  });
}

std::function<void(std::expected<chat::message, chat::error>)> client_bridge::send_result(qint64 conversation, qint64 client_id, QString path)
{
    return [this, conversation, client_id, path = std::move(path), generation = connection_generation_.load()](auto result)
    {
        if (result)
        {
            remove_clipboard_image(path, client_id);
        }
        post_result(generation,
                    [this, conversation, client_id, result = std::move(result)]
                    {
                        auto status = send_status::kSent;
                        if (!result)
                        {
                            auto const& error = result.error();
                            status = error.kind == chat::error_kind::kRpc && error.code == chat::kConversationUnavailable ? send_status::kUnavailable
                                                                                                                          : send_status::kFailed;
                        }
                        emit send_finished(
                            conversation, client_id, result ? to_message_data(*result, friend_remark_) : message_data{}, error_text(result), status);
                    });
    };
}

void client_bridge::get_attachment(qint64 conversation, qint64 message, QString filename, QString target, qint64 item, bool open)
{
    emit download_requested(conversation, message, std::move(filename), std::move(target), open, item);
}

void client_bridge::start_download(qint64 id,
                                   quint64 attempt,
                                   qint64 conversation,
                                   qint64 message,
                                   QString path,
                                   std::shared_ptr<chat::download_control> control,
                                   bool replace,
                                   qint64 item)
{
    auto progress = [this, id, attempt](qint64 bytes, qint64 total)
    {
        QMetaObject::invokeMethod(
            this, [this, id, attempt, bytes, total] { emit download_progress(id, attempt, bytes, total); }, Qt::QueuedConnection);
    };
    auto done = [this, id, attempt](auto result)
    {
        auto error = error_text(result);
        QMetaObject::invokeMethod(
            this, [this, id, attempt, error = std::move(error)] { emit download_finished(id, attempt, error); }, Qt::QueuedConnection);
    };
    chat::download_options options{.control = std::move(control), .progress = std::move(progress), .replace_existing = replace};
    client_->get_attachment(conversation, message, item, path.toStdString(), std::move(options), std::move(done));
}

quint64 client_bridge::get_message_image(qint64 conversation, qint64 message, qint64 item)
{
    auto const request = item ? ++content_request_ : 0;
    auto tmp = std::make_shared<QTemporaryDir>();
    if (!tmp->isValid())
    {
        if (item)
        {
            post_result(connection_generation_.load(),
                        [this, request, message, item, error = tmp->errorString()]
                        { emit bundle_image_received(request, message, item, {}, error); });
        }
        else
        {
            emit message_image_received(conversation, message, {}, tmp->errorString());
        }
        return request;
    }
    auto path = tmp->filePath("preview");
    client_->get_attachment(conversation,
                            message,
                            item,
                            path.toStdString(),
                            {.limit = chat::kMaxImagePreviewSize},
                            [this, request, tmp, path, conversation, message, item, g = connection_generation_.load()](auto result)
                            {
                                QFile file(path);
                                auto error = error_text(result);
                                QByteArray bytes;
                                if (result)
                                {
                                    if (file.open(QIODevice::ReadOnly))
                                    {
                                        bytes = file.read(chat::kMaxImagePreviewSize);
                                    }
                                    if (!file.isOpen() || file.error() != QFileDevice::NoError)
                                    {
                                        error = file.errorString();
                                    }
                                }
                                post_result(g,
                                            [this, request, conversation, message, item, bytes = std::move(bytes), error = std::move(error)]
                                            {
                                                if (item)
                                                {
                                                    emit bundle_image_received(request, message, item, bytes, error);
                                                }
                                                else
                                                {
                                                    emit message_image_received(conversation, message, bytes, error);
                                                }
                                            });
                            });
    return request;
}
