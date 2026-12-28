#ifndef CHAT_QT_SRC_VOICE_RECORDER_HPP
#define CHAT_QT_SRC_VOICE_RECORDER_HPP

#include <expected>
#include <functional>
#include <memory>
#include <vector>

#include <QMediaCaptureSession>
#include <QMediaRecorder>
#include <QObject>
#include <QString>

#include "message_data.hpp"

class QAudioDecoder;

using voice_input = std::function<std::expected<std::unique_ptr<QObject>, QString>(QMediaCaptureSession&)>;

class voice_recorder final : public QObject
{
    Q_OBJECT

   public:
    explicit voice_recorder(voice_input input, QObject* parent = nullptr);
    ~voice_recorder() override;

    void start(QString path);
    void finish();
    void cancel();
    bool busy() const { return stage_ != stage::kIdle; }

   signals:
    void started();
    void elapsed(qint64 duration_ms);
    void recorded(QString path, voice_data voice);
    void failed(QString message);

   private:
    enum class stage
    {
        kIdle,
        kPermission,
        kRecording,
        kStopping,
        kCancelling,
        kAnalyzing,
    };

    void capture();
    void stopped();
    void analyze();
    void complete();
    void fail(QString message);
    void release();

    voice_input input_;
    QMediaCaptureSession session_;
    QMediaRecorder recorder_;
    std::unique_ptr<QObject> source_;
    std::unique_ptr<QAudioDecoder> decoder_;
    std::vector<int> peaks_;
    qint64 frames_ = 0;
    int sample_rate_ = 0;
    QString path_;
    stage stage_ = stage::kIdle;
};

#endif
