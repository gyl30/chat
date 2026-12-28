#ifndef CHAT_QT_SRC_MICROPHONE_INPUT_HPP
#define CHAT_QT_SRC_MICROPHONE_INPUT_HPP

#include <expected>
#include <memory>

#include <QString>

class QMediaCaptureSession;
class QObject;

std::expected<std::unique_ptr<QObject>, QString> microphone_input(QMediaCaptureSession& session);

#endif
