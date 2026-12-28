#ifndef CHAT_QT_SRC_CLIPBOARD_IMAGE_HPP
#define CHAT_QT_SRC_CLIPBOARD_IMAGE_HPP

#include <QString>
#include <expected>

class QImage;
class QUrl;

std::expected<QString, QString> save_clipboard_image(QImage const& image, qint64 client_id);
std::expected<QString, QString> voice_recording_path(qint64 client_id);
void remove_owned_upload(QString const& path, qint64 client_id);
QString local_file_path(QUrl url);

#endif
