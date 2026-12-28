#include "voice_recorder.hpp"

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <utility>

#include <QAudioBuffer>
#include <QAudioDecoder>
#include <QCoreApplication>
#include <QFile>
#include <QMediaFormat>
#include <QPermissions>
#include <QUrl>

#include <chat/voice.hpp>

namespace
{

constexpr int kSampleRate = 16000;
constexpr int kPeakWindowMs = 10;

QAudioFormat analysis_format()
{
    QAudioFormat format;
    format.setSampleRate(kSampleRate);
    format.setChannelCount(1);
    format.setSampleFormat(QAudioFormat::Int16);
    return format;
}

int buffer_peak(QAudioBuffer const& buffer, qint64 first, qint64 count)
{
    auto const channels = buffer.format().channelCount();
    int peak = 0;
    for (qint64 frame = first; frame < first + count; ++frame)
    {
        for (int channel = 0; channel < channels; ++channel)
        {
            auto const index = frame * channels + channel;
            auto const value = buffer.format().sampleFormat() == QAudioFormat::Float
                                   ? static_cast<int>(std::abs(buffer.constData<float>()[index]) * 32767)
                                   : std::abs(static_cast<int>(buffer.constData<qint16>()[index]));
            peak = std::max(peak, value);
        }
    }
    return peak;
}

QByteArray waveform(std::vector<int> const& peaks)
{
    auto const count = std::min<std::size_t>(chat::kMaxVoiceWaveformSamples, std::max<std::size_t>(1, peaks.size()));
    QByteArray result(static_cast<qsizetype>(count), '\0');
    if (peaks.empty())
    {
        return result;
    }
    std::vector<int> buckets(count);
    for (std::size_t i = 0; i < peaks.size(); ++i)
    {
        auto& bucket = buckets[i * count / peaks.size()];
        bucket = std::max(bucket, peaks[i]);
    }
    auto const loudest = std::max(1, *std::ranges::max_element(buckets));
    for (std::size_t i = 0; i < count; ++i)
    {
        result[static_cast<qsizetype>(i)] = static_cast<char>(static_cast<unsigned char>(buckets[i] * 255 / loudest));
    }
    return result;
}

}

voice_recorder::voice_recorder(voice_input input, QObject* parent) : QObject(parent), input_(std::move(input))
{
    session_.setRecorder(&recorder_);
    connect(&recorder_,
            &QMediaRecorder::durationChanged,
            this,
            [this](qint64 duration)
            {
                if (stage_ != stage::kRecording)
                {
                    return;
                }
                emit elapsed(duration);
                if (duration >= chat::kMaxVoiceDurationMs)
                {
                    finish();
                }
            });
    connect(&recorder_,
            &QMediaRecorder::recorderStateChanged,
            this,
            [this](QMediaRecorder::RecorderState state)
            {
                if (state == QMediaRecorder::StoppedState)
                {
                    stopped();
                }
            });
    connect(&recorder_,
            &QMediaRecorder::errorOccurred,
            this,
            [this](QMediaRecorder::Error, QString const& message)
            {
                if (stage_ != stage::kIdle && stage_ != stage::kCancelling)
                {
                    fail(QStringLiteral("录音失败：%1").arg(message));
                }
            });
}

voice_recorder::~voice_recorder()
{
    if (stage_ != stage::kIdle)
    {
        cancel();
    }
}

void voice_recorder::start(QString path)
{
    if (stage_ != stage::kIdle)
    {
        return;
    }
    path_ = std::move(path);
    stage_ = stage::kPermission;
    QMicrophonePermission permission;
    switch (qApp->checkPermission(permission))
    {
        case Qt::PermissionStatus::Granted:
            capture();
            return;
        case Qt::PermissionStatus::Denied:
            fail(QStringLiteral("麦克风权限已被拒绝，请在系统设置中允许本应用使用麦克风"));
            return;
        case Qt::PermissionStatus::Undetermined:
            qApp->requestPermission(permission,
                                    this,
                                    [this](QPermission const& answer)
                                    {
                                        if (stage_ != stage::kPermission)
                                        {
                                            return;
                                        }
                                        if (answer.status() == Qt::PermissionStatus::Granted)
                                        {
                                            capture();
                                        }
                                        else
                                        {
                                            fail(QStringLiteral("麦克风权限已被拒绝，请在系统设置中允许本应用使用麦克风"));
                                        }
                                    });
            return;
    }
}

void voice_recorder::capture()
{
    auto source = input_ ? input_(session_) : std::unexpected(QStringLiteral("未检测到麦克风"));
    if (!source)
    {
        fail(source.error());
        return;
    }
    source_ = std::move(*source);
    QFile::remove(path_);
    QMediaFormat format(QMediaFormat::MPEG4);
    format.setAudioCodec(QMediaFormat::AudioCodec::AAC);
    recorder_.setMediaFormat(format);
    recorder_.setAudioSampleRate(kSampleRate);
    recorder_.setAudioChannelCount(1);
    recorder_.setAudioBitRate(32000);
    recorder_.setOutputLocation(QUrl::fromLocalFile(path_));
    stage_ = stage::kRecording;
    recorder_.record();
    if (stage_ == stage::kRecording)
    {
        emit started();
    }
}

void voice_recorder::finish()
{
    if (stage_ == stage::kPermission)
    {
        cancel();
    }
    else if (stage_ == stage::kRecording)
    {
        stage_ = stage::kStopping;
        recorder_.stop();
    }
}

void voice_recorder::cancel()
{
    if (stage_ == stage::kIdle || stage_ == stage::kCancelling)
    {
        return;
    }
    release();
    stage_ = stage::kCancelling;
    if (recorder_.recorderState() == QMediaRecorder::StoppedState)
    {
        stopped();
    }
    else
    {
        recorder_.stop();
    }
}

void voice_recorder::stopped()
{
    session_.setAudioInput(nullptr);
    session_.setAudioBufferInput(nullptr);
    source_.reset();
    if (stage_ == stage::kStopping)
    {
        analyze();
    }
    else if (stage_ == stage::kCancelling)
    {
        QFile::remove(path_);
        stage_ = stage::kIdle;
    }
}

void voice_recorder::analyze()
{
    stage_ = stage::kAnalyzing;
    peaks_.clear();
    frames_ = 0;
    sample_rate_ = kSampleRate;
    decoder_ = std::make_unique<QAudioDecoder>();
    decoder_->setAudioFormat(analysis_format());
    decoder_->setSource(QUrl::fromLocalFile(path_));
    connect(decoder_.get(),
            &QAudioDecoder::bufferReady,
            this,
            [this]
            {
                auto const buffer = decoder_->read();
                auto const format = buffer.format();
                if (!buffer.isValid() || (format.sampleFormat() != QAudioFormat::Int16 && format.sampleFormat() != QAudioFormat::Float))
                {
                    return;
                }
                sample_rate_ = format.sampleRate();
                auto const window = std::max<qint64>(1, qint64(sample_rate_) * kPeakWindowMs / 1000);
                for (qint64 first = 0; first < buffer.frameCount(); first += window)
                {
                    peaks_.push_back(buffer_peak(buffer, first, std::min(window, buffer.frameCount() - first)));
                }
                frames_ += buffer.frameCount();
            });
    connect(decoder_.get(), &QAudioDecoder::finished, this, &voice_recorder::complete);
    connect(decoder_.get(),
            qOverload<QAudioDecoder::Error>(&QAudioDecoder::error),
            this,
            [this](QAudioDecoder::Error) { fail(QStringLiteral("录音文件无法解析：%1").arg(decoder_->errorString())); });
    decoder_->start();
}

void voice_recorder::complete()
{
    if (stage_ != stage::kAnalyzing)
    {
        return;
    }
    auto const duration = sample_rate_ > 0 ? frames_ * 1000 / sample_rate_ : 0;
    if (duration < chat::kMinVoiceDurationMs)
    {
        fail(QStringLiteral("录音时间太短"));
        return;
    }
    voice_data voice{std::min<qint64>(duration, chat::kMaxVoiceDurationMs), waveform(peaks_)};
    release();
    stage_ = stage::kIdle;
    emit recorded(path_, std::move(voice));
}

void voice_recorder::fail(QString message)
{
    cancel();
    emit failed(std::move(message));
}

void voice_recorder::release()
{
    if (decoder_)
    {
        decoder_->disconnect(this);
        decoder_->stop();
        decoder_.release()->deleteLater();
    }
    peaks_.clear();
}
