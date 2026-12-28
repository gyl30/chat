#ifndef CHAT_QT_SRC_VOICE_PLAYER_HPP
#define CHAT_QT_SRC_VOICE_PLAYER_HPP

#include <QAudioOutput>
#include <QBuffer>
#include <QByteArray>
#include <QCache>
#include <QMediaPlayer>
#include <QObject>
#include <QString>

#include "voice_presentation.hpp"

class voice_player final : public QObject
{
    Q_OBJECT

   public:
    explicit voice_player(QObject* parent = nullptr);

    void toggle(qint64 conversation, qint64 message);
    void receive(qint64 conversation, qint64 message, QByteArray bytes, QString error);
    void stop();
    voice_playback playback(qint64 message) const;

   signals:
    void requested(qint64 conversation, qint64 message);
    void changed(qint64 message);
    void failed(QString message);

   private:
    void play(QByteArray const& bytes);
    void set_state(voice_playback::phase state, qint64 position = 0);
    void abandon(QString message);

    QMediaPlayer player_;
    QAudioOutput output_;
    QBuffer buffer_;
    QCache<qint64, QByteArray> cache_;
    qint64 conversation_ = 0;
    qint64 message_ = 0;
    voice_playback state_;
};

#endif
