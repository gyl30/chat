#include "microphone_input.hpp"

#include <QAudioDevice>
#include <QAudioInput>
#include <QMediaCaptureSession>
#include <QMediaDevices>

std::expected<std::unique_ptr<QObject>, QString> microphone_input(QMediaCaptureSession& session)
{
    auto const device = QMediaDevices::defaultAudioInput();
    if (device.isNull())
    {
        return std::unexpected(QStringLiteral("未检测到麦克风，请连接麦克风后重试"));
    }
    auto input = std::make_unique<QAudioInput>(device);
    session.setAudioInput(input.get());
    return input;
}
