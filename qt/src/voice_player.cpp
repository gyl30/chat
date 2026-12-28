#include "voice_player.hpp"

#include <algorithm>
#include <utility>

#include <QUrl>

#include <chat/voice.hpp>

voice_player::voice_player(QObject* parent) : QObject(parent), cache_(32 * 1024)
{
    player_.setAudioOutput(&output_);
    connect(&player_,
            &QMediaPlayer::playbackStateChanged,
            this,
            [this](QMediaPlayer::PlaybackState state)
            {
                if (!message_ || state_.state == voice_playback::phase::kLoading)
                {
                    return;
                }
                if (state == QMediaPlayer::PlayingState)
                {
                    set_state(voice_playback::phase::kPlaying, player_.position());
                }
                else if (state == QMediaPlayer::PausedState)
                {
                    set_state(voice_playback::phase::kPaused, player_.position());
                }
            });
    connect(&player_,
            &QMediaPlayer::mediaStatusChanged,
            this,
            [this](QMediaPlayer::MediaStatus status)
            {
                if (status == QMediaPlayer::EndOfMedia)
                {
                    stop();
                }
                else if (status == QMediaPlayer::InvalidMedia && message_)
                {
                    abandon(QStringLiteral("语音无法播放：文件格式无效"));
                }
            });
    connect(&player_,
            &QMediaPlayer::positionChanged,
            this,
            [this](qint64 position)
            {
                if (message_ && state_.state != voice_playback::phase::kIdle && state_.state != voice_playback::phase::kLoading)
                {
                    set_state(state_.state, position);
                }
            });
    connect(&player_,
            &QMediaPlayer::errorOccurred,
            this,
            [this](QMediaPlayer::Error, QString const& message)
            {
                if (message_)
                {
                    abandon(QStringLiteral("语音无法播放：%1").arg(message));
                }
            });
}

void voice_player::toggle(qint64 conversation, qint64 message)
{
    if (message == message_)
    {
        switch (state_.state)
        {
            case voice_playback::phase::kPlaying:
                player_.pause();
                return;
            case voice_playback::phase::kPaused:
                player_.play();
                return;
            default:
                return;
        }
    }
    stop();
    conversation_ = conversation;
    message_ = message;
    if (auto const* bytes = cache_.object(message))
    {
        play(*bytes);
        return;
    }
    set_state(voice_playback::phase::kLoading);
    emit requested(conversation, message);
}

void voice_player::receive(qint64 conversation, qint64 message, QByteArray bytes, QString error)
{
    if (!error.isEmpty() || bytes.isEmpty())
    {
        if (message == message_ && conversation == conversation_)
        {
            abandon(error.isEmpty() ? QStringLiteral("语音加载失败") : QStringLiteral("语音加载失败：%1").arg(error));
        }
        return;
    }
    auto const cost = static_cast<int>(std::max<qsizetype>(1, bytes.size() / 1024));
    cache_.insert(message, new QByteArray(std::move(bytes)), cost);
    if (message == message_ && conversation == conversation_ && state_.state == voice_playback::phase::kLoading)
    {
        if (auto const* cached = cache_.object(message))
        {
            play(*cached);
        }
    }
}

void voice_player::play(QByteArray const& bytes)
{
    player_.setSourceDevice(nullptr);
    buffer_.close();
    buffer_.setData(bytes);
    buffer_.open(QIODevice::ReadOnly);
    set_state(voice_playback::phase::kPlaying);
    player_.setSourceDevice(&buffer_, QUrl(QStringLiteral("voice.m4a")));
    player_.play();
}

void voice_player::stop()
{
    auto const previous = std::exchange(message_, 0);
    conversation_ = 0;
    state_ = {};
    player_.stop();
    player_.setSourceDevice(nullptr);
    buffer_.close();
    if (previous)
    {
        emit changed(previous);
    }
}

void voice_player::abandon(QString message)
{
    stop();
    emit failed(std::move(message));
}

voice_playback voice_player::playback(qint64 message) const { return message && message == message_ ? state_ : voice_playback{}; }

void voice_player::set_state(voice_playback::phase state, qint64 position)
{
    state_ = {state, position};
    emit changed(message_);
}
