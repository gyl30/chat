#include "clipboard_image.hpp"

#include <QUrl>

#include <QDebug>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QImage>
#include <QStandardPaths>

namespace
{
QString owned_path(QString const& name)
{
    auto const root = QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation);
    return root.isEmpty() ? QString{} : QDir(root).filePath(QStringLiteral("clipboard/") + name);
}

QString image_path(qint64 client_id) { return owned_path(QStringLiteral("图片-%1.png").arg(client_id)); }

QString voice_path(qint64 client_id) { return owned_path(QStringLiteral("语音-%1.m4a").arg(client_id)); }
}

std::expected<QString, QString> save_clipboard_image(QImage const& image, qint64 client_id)
{
    auto path = image_path(client_id);
    if (path.isEmpty() || !QDir().mkpath(QFileInfo(path).absolutePath()))
    {
        return std::unexpected(QStringLiteral("无法创建剪贴板图片目录"));
    }
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly | QIODevice::NewOnly, QFileDevice::ReadOwner | QFileDevice::WriteOwner))
    {
        return std::unexpected(file.errorString());
    }
    if (!image.save(&file, "PNG") || !file.flush())
    {
        file.remove();
        return std::unexpected(QStringLiteral("剪贴板图片保存失败，请检查磁盘空间和写入权限"));
    }
    return path;
}

std::expected<QString, QString> voice_recording_path(qint64 client_id)
{
    auto path = voice_path(client_id);
    if (path.isEmpty() || !QDir().mkpath(QFileInfo(path).absolutePath()))
    {
        return std::unexpected(QStringLiteral("无法创建录音目录"));
    }
    return path;
}

void remove_owned_upload(QString const& path, qint64 client_id)
{
    if ((path == image_path(client_id) || path == voice_path(client_id)) && QFile::exists(path) && !QFile::remove(path))
    {
        qWarning("无法清理已结束任务的临时上传文件");
    }
}

QString local_file_path(QUrl url)
{
    if (!url.isLocalFile())
    {
        return {};
    }
    if (url.host() == QStringLiteral("localhost"))
    {
        url.setHost({});
    }
    return url.host().isEmpty() ? url.toLocalFile() : QString{};
}
